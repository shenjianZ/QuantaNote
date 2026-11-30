//! 全库问答的混合检索：FTS5 关键词路 + 本地向量路，RRF 融合。
//! 向量路不可用（模型未下载/未加载）时自动退化为纯关键词检索。

use std::collections::HashMap;

use serde::Serialize;

use crate::db::DbState;
use crate::error::AppError;
use crate::services::{embedding_service, search_service};

const CANDIDATE_POOL: usize = 20;
const RRF_K: f32 = 60.0;
const SNIPPET_MAX_CHARS: usize = 600;

#[derive(Debug, Clone, Serialize)]
pub struct RetrievedNote {
    pub note_id: String,
    pub title: String,
    pub snippet: String,
    /// vector | keyword
    pub source: String,
    #[serde(rename = "refIndex")]
    pub ref_index: usize,
    /// 向量余弦相似度（0~1）；纯关键词命中为 null
    #[serde(rename = "similarity")]
    pub similarity: Option<f32>,
}

fn truncate_chars(text: &str, max: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        text.to_string()
    } else {
        chars.into_iter().take(max).collect()
    }
}

fn finalize_snippet(raw: &str) -> String {
    let normalized = raw.trim().replace('\n', " ");
    let collapsed = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&collapsed, SNIPPET_MAX_CHARS)
}

/// 关键词候选：复用 FTS5/LIKE 检索（含中文 trigram）。
fn keyword_candidates(db: &DbState, question: &str) -> Vec<(String, String, String)> {
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let scopes = vec!["content".to_string()];
    search_service::search_items_page_with_options(
        db,
        trimmed,
        None,
        None,
        None,
        None,
        "normal",
        &scopes,
        CANDIDATE_POOL as i64,
        0,
    )
    .map(|page| {
        page.results
            .into_iter()
            .map(|result| (result.id, result.title, result.context))
            .collect()
    })
    .unwrap_or_default()
}

/// 进程内向量行缓存：避免每次提问都把全表向量 BLOB 加载进内存。
/// 指纹 = (该模型向量行数, 最新 updated_at, 已删笔记的向量行数)，
/// 覆盖编辑（updated_at 变）/软删与还原（deleted 计数变）/硬删（行数变）三类失效场景。
struct CachedChunk {
    item_id: String,
    chunk_text: String,
    vector: Vec<f32>,
}

struct VectorCache {
    fingerprint: (i64, String, i64),
    rows: std::sync::Arc<Vec<CachedChunk>>,
}

static VECTOR_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<VectorCache>>> =
    std::sync::OnceLock::new();

fn load_vector_rows(db: &DbState) -> Result<std::sync::Arc<Vec<CachedChunk>>, AppError> {
    // 1) 指纹比对：命中直接返回 Arc 引用，避免重复加载
    let fingerprint: (i64, String, i64) = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        conn.query_row(
            "SELECT COUNT(*), COALESCE(MAX(e.updated_at), ''),
                    COALESCE(SUM(CASE WHEN i.deleted_at IS NOT NULL THEN 1 ELSE 0 END), 0)
             FROM item_embeddings e
             JOIN items i ON i.id = e.item_id
             WHERE e.model_id = ?1",
            rusqlite::params![embedding_service::MODEL_ID],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap_or((0, String::new(), 0))
    };
    let cache_cell = VECTOR_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(cache) = cache_cell.lock() {
        if let Some(entry) = cache.as_ref() {
            if entry.fingerprint == fingerprint {
                return Ok(entry.rows.clone());
            }
        }
    }

    // 2) 未命中：加载未删笔记的全部向量行并写入缓存
    let rows: Vec<CachedChunk> = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT e.item_id, e.chunk_text, e.embedding
                 FROM item_embeddings e
                 JOIN items i ON i.id = e.item_id
                 WHERE i.deleted_at IS NULL AND e.model_id = ?1",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mapped = stmt
            .query_map(rusqlite::params![embedding_service::MODEL_ID], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        mapped
            .filter_map(|row| row.ok())
            .map(|(item_id, chunk_text, bytes)| {
                let vector = bytes
                    .chunks_exact(4)
                    .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                    .collect();
                CachedChunk {
                    item_id,
                    chunk_text,
                    vector,
                }
            })
            .collect()
    };
    let rows = std::sync::Arc::new(rows);
    if let Ok(mut cache) = cache_cell.lock() {
        *cache = Some(VectorCache {
            fingerprint,
            rows: rows.clone(),
        });
    }
    Ok(rows)
}

/// 向量候选：问题嵌入 → 全表余弦（已归一化 → 点积），按笔记取最高分块。
/// min_score 过滤低相关笔记（0 = 不过滤），仅作用于向量路。
#[allow(clippy::type_complexity)]
fn vector_candidates(
    db: &DbState,
    question: &str,
    min_score: f32,
) -> Result<Vec<(String, f32, String, String)>, AppError> {
    if !embedding_service::model_files_present() {
        return Ok(Vec::new());
    }
    let query_vector = {
        let owned = vec![question.trim().to_string()];
        tokio::task::block_in_place(|| embedding_service::embed_texts_blocking(&owned))?
            .into_iter()
            .next()
            .ok_or_else(|| AppError::SyncError("问题嵌入结果为空".to_string()))?
    };

    let rows = load_vector_rows(db)?;

    // per-item 最高分块（Top-N）
    let mut best: HashMap<String, (f32, String)> = HashMap::new();
    for row in rows.iter() {
        let mut score = 0.0f32;
        for (index, value) in row.vector.iter().enumerate() {
            if index < query_vector.len() {
                score += value * query_vector[index];
            }
        }
        if min_score > 0.0 && score < min_score {
            continue;
        }
        match best.get_mut(&row.item_id) {
            Some(entry) => {
                if score > entry.0 {
                    entry.0 = score;
                    entry.1 = row.chunk_text.clone();
                }
            }
            None => {
                best.insert(row.item_id.clone(), (score, row.chunk_text.clone()));
            }
        }
    }
    let mut ranked: Vec<(String, f32, String)> = best
        .into_iter()
        .map(|(item_id, (score, chunk))| (item_id, score, chunk))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(CANDIDATE_POOL);

    // 补标题
    let mut results = Vec::with_capacity(ranked.len());
    for (item_id, score, chunk) in ranked {
        let title: String = {
            let conn = db
                .conn
                .lock()
                .map_err(|e| AppError::Database(e.to_string()))?;
            conn.query_row(
                "SELECT title FROM items WHERE id = ?1",
                rusqlite::params![item_id],
                |row| row.get(0),
            )
            .unwrap_or_default()
        };
        results.push((item_id, score, title, chunk));
    }
    Ok(results)
}

/// 笔记是否被 frontmatter `rag: false` 排除出全库问答。查不到/无 frontmatter 时默认参与。
fn is_rag_disabled(db: &DbState, item_id: &str) -> bool {
    let content: Option<String> = match db.conn.lock() {
        Ok(conn) => conn
            .query_row(
                "SELECT content FROM items WHERE id = ?1",
                rusqlite::params![item_id],
                |row| row.get(0),
            )
            .ok(),
        Err(_) => None,
    };
    content
        .as_deref()
        .map(crate::services::markdown_io_service::note_rag_disabled)
        .unwrap_or(false)
}

/// 混合检索入口：RRF 融合关键词与向量两路候选，排除当前笔记、回收站与 `rag: false` 笔记。
/// min_score 为向量相似度阈值（0 = 不过滤），仅作用于向量路候选。
pub fn retrieve(
    db: &DbState,
    question: &str,
    exclude_item_id: Option<&str>,
    top_k: usize,
    min_score: f32,
) -> Result<Vec<RetrievedNote>, AppError> {
    let keyword = keyword_candidates(db, question);
    // 向量路失败（模型缺失/推理错误）静默降级为纯关键词
    let vector = vector_candidates(db, question, min_score).unwrap_or_default();

    // RRF: score = Σ 1/(K + rank)
    let mut fused: HashMap<String, (f32, String, String)> = HashMap::new();
    for (rank, (note_id, title, snippet)) in keyword.iter().enumerate() {
        let score = 1.0 / (RRF_K + rank as f32);
        let entry = fused
            .entry(note_id.clone())
            .or_insert((0.0, title.clone(), String::new()));
        entry.0 += score;
        if entry.2.is_empty() {
            entry.2 = snippet.clone();
        }
    }
    for (rank, (note_id, _score, title, snippet)) in vector.iter().enumerate() {
        let score = 1.0 / (RRF_K + rank as f32);
        let entry = fused
            .entry(note_id.clone())
            .or_insert((0.0, title.clone(), snippet.clone()));
        entry.0 += score;
        // 向量命中片段通常更贴题，优先展示
        entry.2 = snippet.clone();
        entry.1 = title.clone();
    }

    let mut ranked: Vec<(String, f32, String, String, String, Option<f32>)> = fused
        .into_iter()
        .map(|(note_id, (score, title, snippet))| {
            // 向量路命中的余弦相似度（多路命中取最高值）
            let similarity = vector
                .iter()
                .filter(|(id, _, _, _)| id == &note_id)
                .map(|(_, cos, _, _)| *cos)
                .fold(None::<f32>, |best, value| {
                    Some(best.map_or(value, |best| best.max(value)))
                });
            let source = if similarity.is_some() {
                "vector"
            } else {
                "keyword"
            };
            (
                note_id,
                score,
                title,
                snippet,
                source.to_string(),
                similarity,
            )
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));

    let keyword_ids: Vec<&String> = keyword.iter().map(|(id, _, _)| id).collect();
    let mut results = Vec::new();
    for (index, (note_id, _score, title, snippet, source, similarity)) in
        ranked.into_iter().enumerate()
    {
        if Some(note_id.as_str()) == exclude_item_id {
            continue;
        }
        // frontmatter 标记 rag:false 的笔记不进入 AI 上下文（索引层已跳过，这里兜底过滤两路候选）
        if is_rag_disabled(db, &note_id) {
            continue;
        }
        if results.len() >= top_k {
            break;
        }
        let source = if source == "vector" && keyword_ids.contains(&&note_id) {
            "hybrid".to_string()
        } else {
            source
        };
        results.push(RetrievedNote {
            note_id,
            title,
            snippet: finalize_snippet(&snippet),
            source,
            ref_index: index + 1,
            similarity,
        });
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_normalization_and_truncation() {
        assert_eq!(finalize_snippet("  hello \n world  "), "hello world");
        let long = "字".repeat(1000);
        assert_eq!(finalize_snippet(&long).chars().count(), SNIPPET_MAX_CHARS);
    }

    #[test]
    fn retrieve_falls_back_to_keyword_without_model() {
        let db = crate::test_support::test_db();
        crate::services::item_service::create_item(
            &db,
            "Rust 笔记".to_string(),
            "note".to_string(),
            Some("Rust 所有权与生命周期".to_string()),
        )
        .unwrap();
        crate::services::item_service::create_item(
            &db,
            "无关笔记".to_string(),
            "note".to_string(),
            Some("无关内容".to_string()),
        )
        .unwrap();

        // 无模型文件 → 向量路为空，关键词路仍工作
        let results = retrieve(&db, "Rust 所有权", None, 5, 0.0).unwrap();
        assert!(!results.is_empty());
        assert_eq!(results[0].title, "Rust 笔记");
        assert_eq!(results[0].source, "keyword");
        assert_eq!(results[0].ref_index, 1);
    }

    #[test]
    fn retrieve_excludes_current_note() {
        let db = crate::test_support::test_db();
        let item = crate::services::item_service::create_item(
            &db,
            "目标笔记".to_string(),
            "note".to_string(),
            Some("Rust 内容".to_string()),
        )
        .unwrap();
        crate::services::item_service::create_item(
            &db,
            "另一篇 Rust".to_string(),
            "note".to_string(),
            Some("Rust 其他".to_string()),
        )
        .unwrap();

        let results = retrieve(&db, "Rust", Some(&item.id), 5, 0.0).unwrap();
        assert!(results.iter().all(|note| note.note_id != item.id));
        assert!(!results.is_empty());
    }

    #[test]
    fn retrieve_skips_rag_disabled_notes() {
        let db = crate::test_support::test_db();
        // 隐私笔记：frontmatter rag: false，关键词与向量路都不应返回
        crate::services::item_service::create_item(
            &db,
            "私密笔记".to_string(),
            "note".to_string(),
            Some("---\nrag: false\n---\nRust 银行账号 密码".to_string()),
        )
        .unwrap();
        crate::services::item_service::create_item(
            &db,
            "公开笔记".to_string(),
            "note".to_string(),
            Some("Rust 公开内容".to_string()),
        )
        .unwrap();

        let results = retrieve(&db, "Rust", None, 5, 0.0).unwrap();
        assert!(results.iter().all(|note| note.title != "私密笔记"));
        assert!(results.iter().any(|note| note.title == "公开笔记"));

        // 索引层：rag:false 的笔记不产生向量（无模型环境下验证跳过逻辑不报错）。
        // 注意：id 查询的 MutexGuard 必须在块内显式释放——内联参数会让 guard 活到
        // 语句结束，与 index_item_blocking 内部的 conn.lock() 形成同线程自死锁。
        let private_id: String = {
            let conn = db.conn.lock().unwrap();
            conn.query_row(
                "SELECT id FROM items WHERE title = '私密笔记'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
        };
        let chunks = crate::services::embedding_service::index_item_blocking(
            &db,
            &private_id,
            "私密笔记",
            "---\nrag: false\n---\nRust 银行账号 密码",
        )
        .unwrap();
        assert_eq!(chunks, 0);
    }
}
