//! 本地 embedding 推理与笔记向量索引（全库问答 RAG 的向量路）。
//!
//! 模型：BAAI/bge-small-zh-v1.5（BERT 架构，512 token，384 维，~90MB safetensors），
//! candle 纯 Rust CPU 推理，全平台（含 Android）无需外部二进制。
//! 模型文件首用时从 HuggingFace 下载到 ~/.quantanote/models/（支持镜像源），
//! 推理全本地，笔记内容不外发。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;

use serde::Serialize;
use tokenizers::Tokenizer;

use crate::db::DbState;
use crate::error::AppError;
use crate::utils::ids::new_id;
use crate::utils::paths;

pub const MODEL_ID: &str = "bge-small-zh-v1.5";
pub const EMBEDDING_DIM: usize = 384;
const MAX_CHUNK_CHARS: usize = 500;
const MAX_CHUNKS_PER_ITEM: usize = 16;
const HF_BASE: &str = "https://huggingface.co/BAAI/bge-small-zh-v1.5/resolve/main";
const MODEL_FILES: [&str; 3] = ["model.safetensors", "tokenizer.json", "config.json"];

#[derive(Serialize)]
pub struct EmbeddingStatus {
    pub model_downloaded: bool,
    pub runtime_ready: bool,
    pub indexed_items: i64,
    pub chunk_count: i64,
    pub model_id: String,
    pub dim: usize,
}

pub fn model_dir() -> PathBuf {
    paths::quantanote_dir().join("models").join(MODEL_ID)
}

pub fn model_files_present() -> bool {
    let dir = model_dir();
    MODEL_FILES.iter().all(|name| dir.join(name).is_file())
}

/// 从本地目录导入模型文件（离线环境无法联网下载时使用）。
/// 所需三个文件齐备才复制，任一缺失直接报错不产生半成品目录。
pub fn import_model_from_dir(source_dir: &str) -> Result<(), AppError> {
    let source = PathBuf::from(source_dir);
    for name in MODEL_FILES {
        if !source.join(name).is_file() {
            return Err(AppError::Validation(format!(
                "所选目录缺少模型文件: {}（需要 model.safetensors / tokenizer.json / config.json）",
                name
            )));
        }
    }
    let target = model_dir();
    std::fs::create_dir_all(&target).map_err(|e| AppError::Io(e.to_string()))?;
    for name in MODEL_FILES {
        std::fs::copy(source.join(name), target.join(name))
            .map_err(|e| AppError::Io(format!("复制 {} 失败: {}", name, e)))?;
    }
    Ok(())
}

/// 批量索引（重建/差量补建）的取消标志：置位后循环在当前篇完成后提前返回。
static INDEXING_CANCELLED: AtomicBool = AtomicBool::new(false);

/// 请求取消正在进行的批量索引；返回是否成功置位。
pub fn request_cancel_indexing() -> bool {
    !INDEXING_CANCELLED.swap(true, Ordering::SeqCst)
}

fn indexing_cancelled() -> bool {
    INDEXING_CANCELLED.load(Ordering::SeqCst)
}

fn clear_indexing_cancel() {
    INDEXING_CANCELLED.store(false, Ordering::SeqCst);
}

fn resolve_download_base(mirror: Option<&str>) -> String {
    match mirror {
        Some(value) => {
            let trimmed = value.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                HF_BASE.to_string()
            } else if trimmed.ends_with("/resolve/main") || trimmed.contains("/resolve/") {
                trimmed.to_string()
            } else {
                // 形如 https://hf-mirror.com：镜像站点直接拼模型路径
                format!("{}/BAAI/{}/resolve/main", trimmed, MODEL_ID)
            }
        }
        None => HF_BASE.to_string(),
    }
}

/// 下载模型三件套（流式 + 进度回调，.part 临时文件原子落盘）。
pub async fn download_model(
    mirror: Option<String>,
    on_progress: impl Fn(&str, u64, u64),
) -> Result<(), AppError> {
    let base = resolve_download_base(mirror.as_deref());
    let dir = model_dir();
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Io(e.to_string()))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|e| AppError::Io(e.to_string()))?;

    for filename in MODEL_FILES {
        let target = dir.join(filename);
        if target.is_file() {
            continue;
        }
        let url = format!("{}/{}", base, filename);
        on_progress(filename, 0, 0);
        let response = client
            .get(&url)
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("下载 {} 失败: {}", filename, e)))?;
        if !response.status().is_success() {
            return Err(AppError::SyncError(format!(
                "下载 {} 失败: HTTP {}（可在设置中配置镜像源）",
                filename,
                response.status().as_u16()
            )));
        }
        let total = response.content_length().unwrap_or(0);
        let part_path = dir.join(format!("{}.part", filename));
        let mut file =
            std::fs::File::create(&part_path).map_err(|e| AppError::Io(e.to_string()))?;
        let mut stream = response;
        let mut downloaded: u64 = 0;
        let mut buffer = Vec::new();
        while let Some(chunk) = stream
            .chunk()
            .await
            .map_err(|e| AppError::SyncError(format!("下载 {} 中断: {}", filename, e)))?
        {
            buffer.extend_from_slice(&chunk);
            if buffer.len() >= 64 * 1024 {
                use std::io::Write;
                file.write_all(&buffer)
                    .map_err(|e| AppError::Io(e.to_string()))?;
                downloaded += buffer.len() as u64;
                buffer.clear();
                on_progress(filename, downloaded, total);
            }
        }
        if !buffer.is_empty() {
            use std::io::Write;
            file.write_all(&buffer)
                .map_err(|e| AppError::Io(e.to_string()))?;
            downloaded += buffer.len() as u64;
            on_progress(filename, downloaded, total);
        }
        drop(file);
        std::fs::rename(&part_path, &target).map_err(|e| AppError::Io(e.to_string()))?;
    }
    Ok(())
}

/// 正文分块：剥 frontmatter → 按空行分段 → 聚合到 ~MAX_CHUNK_CHARS，超长段落硬切，上限 16 块。
pub fn split_into_chunks(content: &str) -> Vec<String> {
    let body = crate::services::markdown_io_service::strip_markdown_frontmatter(content);
    let text = body.trim();
    if text.is_empty() {
        return Vec::new();
    }

    let mut paragraphs: Vec<String> = text
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .flat_map(|paragraph| {
            if paragraph.chars().count() <= MAX_CHUNK_CHARS {
                vec![paragraph.to_string()]
            } else {
                // 超长段落：按行聚合，单行仍超限则硬切
                let mut slices = Vec::new();
                let mut current = String::new();
                let flush = |current: &mut String, slices: &mut Vec<String>| {
                    while current.chars().count() > MAX_CHUNK_CHARS {
                        let head: String = current.chars().take(MAX_CHUNK_CHARS).collect();
                        slices.push(head);
                        let rest: String = current.chars().skip(MAX_CHUNK_CHARS).collect();
                        *current = rest;
                    }
                    if !current.trim().is_empty() {
                        slices.push(current.trim().to_string());
                        current.clear();
                    }
                };
                for line in paragraph.split_inclusive('\n') {
                    if current.chars().count() + line.chars().count() > MAX_CHUNK_CHARS
                        && !current.is_empty()
                    {
                        flush(&mut current, &mut slices);
                    }
                    current.push_str(line);
                }
                if !current.is_empty() {
                    flush(&mut current, &mut slices);
                }
                slices
            }
        })
        .collect();

    // 聚合相邻段落到块
    let mut chunks: Vec<String> = Vec::new();
    let mut buffer = String::new();
    for paragraph in paragraphs.drain(..) {
        let paragraph_len = paragraph.chars().count();
        let buffer_len = buffer.chars().count();
        if buffer_len > 0 && buffer_len + paragraph_len + 1 > MAX_CHUNK_CHARS {
            chunks.push(buffer.clone());
            buffer.clear();
        }
        if buffer.is_empty() {
            buffer = paragraph;
        } else {
            buffer.push('\n');
            buffer.push_str(&paragraph);
        }
    }
    if !buffer.is_empty() {
        chunks.push(buffer);
    }

    chunks.truncate(MAX_CHUNKS_PER_ITEM);
    chunks
}

// ---------- 推理运行时 ----------

struct EmbeddingRuntime {
    model: candle_transformers::models::bert::BertModel,
    tokenizer: Tokenizer,
}

static RUNTIME: OnceLock<Mutex<Option<EmbeddingRuntime>>> = OnceLock::new();

fn runtime_cell() -> &'static Mutex<Option<EmbeddingRuntime>> {
    RUNTIME.get_or_init(|| Mutex::new(None))
}

pub fn runtime_ready() -> bool {
    runtime_cell()
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

/// 从磁盘加载模型（幂等；已加载则跳过）。调用方应在 blocking 线程调用。
pub fn load_runtime() -> Result<(), AppError> {
    if runtime_ready() {
        return Ok(());
    }
    if !model_files_present() {
        return Err(AppError::Validation(
            "向量模型尚未下载，请先在设置 → AI 服务中下载模型".to_string(),
        ));
    }
    let dir = model_dir();
    let device = candle_core::Device::Cpu;
    let config_file = std::fs::File::open(dir.join("config.json"))
        .map_err(|e| AppError::Io(format!("读取模型配置失败: {}", e)))?;
    let config: candle_transformers::models::bert::Config = serde_json::from_reader(config_file)
        .map_err(|e| AppError::SyncError(format!("解析模型配置失败: {}", e)))?;
    let weights = dir.join("model.safetensors");
    let vb = unsafe {
        candle_nn::VarBuilder::from_mmaped_safetensors(&[weights], candle_core::DType::F32, &device)
    }
    .map_err(|e| AppError::SyncError(format!("加载模型权重失败: {}", e)))?;
    let model = candle_transformers::models::bert::BertModel::load(vb, &config)
        .map_err(|e| AppError::SyncError(format!("初始化模型失败: {}", e)))?;

    let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
        .map_err(|e| AppError::SyncError(format!("加载分词器失败: {}", e)))?;
    use tokenizers::{PaddingDirection, PaddingParams, TruncationParams};
    let padding = PaddingParams {
        strategy: tokenizers::PaddingStrategy::BatchLongest,
        direction: PaddingDirection::Right,
        pad_id: 0,
        pad_token: "[PAD]".to_string(),
        ..Default::default()
    };
    let truncation = TruncationParams {
        max_length: 512,
        ..Default::default()
    };
    tokenizer
        .with_padding(Some(padding))
        .with_truncation(Some(truncation))
        .map_err(|e| AppError::SyncError(format!("配置分词器失败: {}", e)))?;

    let mut guard = runtime_cell()
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    *guard = Some(EmbeddingRuntime { model, tokenizer });
    Ok(())
}

/// 批量嵌入（CLS pooling + L2 归一化）。blocking 调用；单批上限 16 条。
pub fn embed_texts_blocking(texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    load_runtime()?;
    let guard = runtime_cell()
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let runtime = guard
        .as_ref()
        .ok_or_else(|| AppError::SyncError("向量模型未加载".to_string()))?;

    let mut results = Vec::with_capacity(texts.len());
    for batch in texts.chunks(16) {
        let encodings = runtime
            .tokenizer
            .encode_batch(batch.to_vec(), true)
            .map_err(|e| AppError::SyncError(format!("分词失败: {}", e)))?;
        let max_len = encodings
            .iter()
            .map(|encoding| encoding.get_ids().len())
            .max()
            .unwrap_or(1);
        let mut ids = Vec::with_capacity(encodings.len() * max_len);
        let mut mask = Vec::with_capacity(encodings.len() * max_len);
        for encoding in &encodings {
            let encoding_ids = encoding.get_ids();
            let encoding_mask = encoding.get_attention_mask();
            ids.extend_from_slice(encoding_ids);
            mask.extend_from_slice(encoding_mask);
            for _ in encoding_ids.len()..max_len {
                ids.push(0);
                mask.push(0);
            }
        }
        let input_ids = candle_core::Tensor::from_vec(
            ids,
            (encodings.len(), max_len),
            &candle_core::Device::Cpu,
        )
        .map_err(|e| AppError::SyncError(format!("构建输入失败: {}", e)))?;
        let attention_mask = candle_core::Tensor::from_vec(
            mask,
            (encodings.len(), max_len),
            &candle_core::Device::Cpu,
        )
        .map_err(|e| AppError::SyncError(format!("构建注意力掩码失败: {}", e)))?;
        let token_type_ids = input_ids
            .zeros_like()
            .map_err(|e| AppError::SyncError(format!("构建类型张量失败: {}", e)))?;

        let hidden = runtime
            .model
            .forward(&input_ids, &token_type_ids, Some(&attention_mask))
            .map_err(|e| AppError::SyncError(format!("模型推理失败: {}", e)))?;
        // CLS pooling: [batch, seq, hidden] → [batch, hidden]
        let cls = hidden
            .narrow(1, 0, 1)
            .and_then(|t| t.squeeze(1))
            .map_err(|e| AppError::SyncError(format!("CLS 提取失败: {}", e)))?;
        let vectors = cls
            .to_vec2::<f32>()
            .map_err(|e| AppError::SyncError(format!("读取嵌入结果失败: {}", e)))?;
        for mut vector in vectors {
            let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for value in vector.iter_mut() {
                    *value /= norm;
                }
            }
            results.push(vector);
        }
    }
    Ok(results)
}

// ---------- 索引操作 ----------

fn f32_vec_to_bytes(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

pub fn remove_item_embeddings(db: &DbState, item_id: &str) -> Result<(), AppError> {
    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    conn.execute(
        "DELETE FROM item_embeddings WHERE item_id = ?1",
        rusqlite::params![item_id],
    )
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// 为单篇笔记重建向量（标题并入首块提升召回）。返回块数。
/// frontmatter 标记 `rag: false` 的笔记不参与全库问答：清掉已有向量并返回 0。
pub fn index_item_blocking(
    db: &DbState,
    item_id: &str,
    title: &str,
    content: &str,
) -> Result<usize, AppError> {
    if crate::services::markdown_io_service::note_rag_disabled(content) {
        remove_item_embeddings(db, item_id)?;
        return Ok(0);
    }
    let chunks = split_into_chunks(content);
    if chunks.is_empty() {
        remove_item_embeddings(db, item_id)?;
        return Ok(0);
    }
    let mut inputs: Vec<String> = Vec::with_capacity(chunks.len());
    for (index, chunk) in chunks.iter().enumerate() {
        if index == 0 {
            inputs.push(format!("{}\n{}", title, chunk));
        } else {
            inputs.push(chunk.clone());
        }
    }
    let vectors = embed_texts_blocking(&inputs)?;

    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    conn.execute(
        "DELETE FROM item_embeddings WHERE item_id = ?1",
        rusqlite::params![item_id],
    )
    .map_err(|e| AppError::Database(e.to_string()))?;
    let now = chrono::Utc::now().to_rfc3339();
    for (index, vector) in vectors.iter().enumerate() {
        conn.execute(
            "INSERT INTO item_embeddings (id, item_id, chunk_index, embedding, chunk_text, model_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                new_id("emb"),
                item_id,
                index as i64,
                f32_vec_to_bytes(vector),
                inputs[index],
                MODEL_ID,
                now
            ],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
    }
    Ok(vectors.len())
}

pub fn embedding_status(db: &DbState) -> EmbeddingStatus {
    let (indexed_items, chunk_count) = db
        .conn
        .lock()
        .ok()
        .and_then(|conn| {
            let items: i64 = conn
                .query_row(
                    "SELECT COUNT(DISTINCT item_id) FROM item_embeddings",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            let chunks: i64 = conn
                .query_row("SELECT COUNT(*) FROM item_embeddings", [], |row| row.get(0))
                .unwrap_or(0);
            Some((items, chunks))
        })
        .unwrap_or((0, 0));
    EmbeddingStatus {
        model_downloaded: model_files_present(),
        runtime_ready: runtime_ready(),
        indexed_items,
        chunk_count,
        model_id: MODEL_ID.to_string(),
        dim: EMBEDDING_DIM,
    }
}

/// 批量索引结果：已索引笔记数与是否被用户取消。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct IndexRunOutcome {
    pub indexed: usize,
    pub cancelled: bool,
}

/// 全量重建向量索引（回收站除外），逐篇回调进度；支持取消（当前篇完成后停止）。
pub fn rebuild_all_blocking(
    db: &DbState,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<IndexRunOutcome, AppError> {
    load_runtime()?;
    clear_indexing_cancel();
    let items: Vec<(String, String, String)> = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, content FROM items
                 WHERE deleted_at IS NULL AND (content IS NOT NULL AND TRIM(content) != '')
                 ORDER BY created_at ASC",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Database(e.to_string()))?
    };

    let total = items.len();
    let mut indexed = 0usize;
    let mut cancelled = false;
    for (index, (item_id, title, content)) in items.into_iter().enumerate() {
        if indexing_cancelled() {
            cancelled = true;
            break;
        }
        match index_item_blocking(db, &item_id, &title, &content) {
            Ok(chunks) => {
                if chunks > 0 {
                    indexed += 1;
                }
            }
            Err(error) => {
                log::warn!("笔记 {} 向量索引失败: {}", item_id, error);
            }
        }
        on_progress(index + 1, total);
    }
    Ok(IndexRunOutcome { indexed, cancelled })
}

/// 差量补建：仅为"未删除且有内容、但当前模型尚无向量"的笔记补索引。
/// 用于开启 RAG 或模型下载完成后，自动补齐关闭期间创建/编辑漏掉的笔记。
/// 模型未就绪时静默返回（indexed=0），不视为错误。
pub fn reindex_missing_blocking(
    db: &DbState,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<IndexRunOutcome, AppError> {
    if !model_files_present() {
        return Ok(IndexRunOutcome {
            indexed: 0,
            cancelled: false,
        });
    }
    load_runtime()?;
    clear_indexing_cancel();
    let items: Vec<(String, String, String)> = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT i.id, i.title, i.content
                 FROM items i
                 LEFT JOIN item_embeddings e ON e.item_id = i.id AND e.model_id = ?1
                 WHERE i.deleted_at IS NULL AND e.item_id IS NULL
                   AND (i.content IS NOT NULL AND TRIM(i.content) != '')
                 ORDER BY i.created_at ASC",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(rusqlite::params![MODEL_ID], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Database(e.to_string()))?
    };

    let total = items.len();
    let mut indexed = 0usize;
    let mut cancelled = false;
    for (index, (item_id, title, content)) in items.into_iter().enumerate() {
        if indexing_cancelled() {
            cancelled = true;
            break;
        }
        match index_item_blocking(db, &item_id, &title, &content) {
            Ok(chunks) => {
                if chunks > 0 {
                    indexed += 1;
                }
            }
            Err(error) => {
                log::warn!("笔记 {} 差量补建失败: {}", item_id, error);
            }
        }
        on_progress(index + 1, total);
    }
    Ok(IndexRunOutcome { indexed, cancelled })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_chunks_respects_limits() {
        let content = "---\nstatus: inbox\n---\n\n第一段内容。\n\n第二段内容。";
        let chunks = split_into_chunks(content);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].contains("第一段内容"));
        assert!(!chunks[0].contains("status"));

        let long: String = "段落。".repeat(600);
        let content = format!("{}\n\n{}", long, long);
        let chunks = split_into_chunks(&content);
        assert!(chunks.len() >= 2);
        assert!(chunks.len() <= MAX_CHUNKS_PER_ITEM);
        for chunk in &chunks {
            // 单段超长时允许块内多段聚合，但任何块不超过上限的 1.5 倍
            assert!(chunk.chars().count() <= MAX_CHUNK_CHARS * 3 / 2 + 8);
        }
    }

    #[test]
    fn split_chunks_empty_content() {
        assert!(split_into_chunks("").is_empty());
        assert!(split_into_chunks("---\nstatus: inbox\n---\n").is_empty());
    }

    #[test]
    fn download_base_resolves_mirror() {
        assert_eq!(
            resolve_download_base(Some("https://hf-mirror.com")),
            format!("https://hf-mirror.com/BAAI/{}/resolve/main", MODEL_ID)
        );
        assert_eq!(resolve_download_base(None), HF_BASE);
        assert_eq!(
            resolve_download_base(Some(
                "https://example.com/BAAI/bge-small-zh-v1.5/resolve/main/"
            )),
            "https://example.com/BAAI/bge-small-zh-v1.5/resolve/main"
        );
    }

    #[test]
    fn bytes_roundtrip() {
        let vector = vec![0.5f32, -1.25, 3.0];
        let bytes = f32_vec_to_bytes(&vector);
        assert_eq!(bytes.len(), 12);
        let restored: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
        assert_eq!(restored, vector);
    }
}
