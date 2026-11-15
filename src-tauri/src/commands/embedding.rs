//! 向量索引（全库问答 RAG）命令：状态查询、模型下载、索引重建、单篇索引。

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::db::DbState;
use crate::error::AppError;
use crate::services::embedding_service;

const PROGRESS_EVENT: &str = "quantanote-embedding-progress";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct EmbeddingProgress {
    phase: String,
    filename: String,
    current: usize,
    total: usize,
    /// phase=done 时标记本次批量索引是否被用户取消
    cancelled: bool,
}

#[tauri::command]
pub fn get_embedding_status(db: State<'_, DbState>) -> embedding_service::EmbeddingStatus {
    embedding_service::embedding_status(&db)
}

#[tauri::command]
pub async fn download_embedding_model(
    app: AppHandle,
    mirror: Option<String>,
) -> Result<(), AppError> {
    let _ = app.emit(
        PROGRESS_EVENT,
        EmbeddingProgress {
            phase: "downloading".to_string(),
            filename: String::new(),
            current: 0,
            total: 0,
            cancelled: false,
        },
    );
    let result = embedding_service::download_model(mirror, |filename, downloaded, total| {
        let _ = app.emit(
            PROGRESS_EVENT,
            EmbeddingProgress {
                phase: "downloading".to_string(),
                filename: filename.to_string(),
                current: downloaded as usize,
                total: total as usize,
                cancelled: false,
            },
        );
    })
    .await;
    if result.is_ok() {
        // 下载完成即尝试加载（在 blocking 线程）
        let loaded = tokio::task::spawn_blocking(|| embedding_service::load_runtime())
            .await
            .map_err(|e| AppError::SyncError(e.to_string()));
        if let Err(error) = loaded.and_then(|r| r) {
            log::warn!("模型下载完成但加载失败: {}", error);
        }
        let _ = app.emit(
            PROGRESS_EVENT,
            EmbeddingProgress {
                phase: "done".to_string(),
                filename: String::new(),
                current: 1,
                total: 1,
                cancelled: false,
            },
        );
    }
    result
}

#[tauri::command]
pub async fn rebuild_embeddings(
    db: State<'_, DbState>,
    app: AppHandle,
) -> Result<embedding_service::IndexRunOutcome, AppError> {
    let db_handle = db.inner().clone();
    let emitter = app.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        embedding_service::rebuild_all_blocking(&db_handle, |current, total| {
            let _ = emitter.emit(
                PROGRESS_EVENT,
                EmbeddingProgress {
                    phase: "indexing".to_string(),
                    filename: String::new(),
                    current,
                    total,
                    cancelled: false,
                },
            );
        })
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))??;

    let _ = app.emit(
        PROGRESS_EVENT,
        EmbeddingProgress {
            phase: "done".to_string(),
            filename: String::new(),
            current: outcome.indexed,
            total: outcome.indexed,
            cancelled: outcome.cancelled,
        },
    );
    Ok(outcome)
}

/// 差量补建：为开启 RAG 前或模型缺失期间创建/编辑的笔记补齐向量。
/// 由前端在 RAG 开启、模型下载完成后调用；模型未就绪时返回 indexed=0。
#[tauri::command]
pub async fn ensure_embedding_index(
    db: State<'_, DbState>,
    app: AppHandle,
) -> Result<embedding_service::IndexRunOutcome, AppError> {
    let db_handle = db.inner().clone();
    let emitter = app.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        embedding_service::reindex_missing_blocking(&db_handle, |current, total| {
            if current % 10 == 0 || current == total {
                let _ = emitter.emit(
                    PROGRESS_EVENT,
                    EmbeddingProgress {
                        phase: "indexing".to_string(),
                        filename: String::new(),
                        current,
                        total,
                        cancelled: false,
                    },
                );
            }
        })
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))??;

    if outcome.indexed > 0 {
        let _ = app.emit(
            PROGRESS_EVENT,
            EmbeddingProgress {
                phase: "done".to_string(),
                filename: String::new(),
                current: outcome.indexed,
                total: outcome.indexed,
                cancelled: outcome.cancelled,
            },
        );
    }
    Ok(outcome)
}

/// 取消正在进行的批量索引（全量重建或差量补建）。
#[tauri::command]
pub fn cancel_embedding_rebuild() {
    embedding_service::request_cancel_indexing();
}

/// 从本地目录导入 embedding 模型文件（离线环境使用）。
#[tauri::command]
pub async fn import_embedding_model_from_dir(source_dir: String) -> Result<(), AppError> {
    // 复制 + 加载都可能耗时，放 blocking 线程
    tokio::task::spawn_blocking(move || {
        embedding_service::import_model_from_dir(&source_dir)?;
        if let Err(error) = embedding_service::load_runtime() {
            log::warn!("导入的模型加载失败: {}", error);
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}

/// 单篇笔记重建索引（前端在保存后触发，仅当全库问答开启且模型就绪）。
#[tauri::command]
pub async fn reindex_item_embedding(
    db: State<'_, DbState>,
    item_id: String,
) -> Result<(), AppError> {
    if !embedding_service::model_files_present() {
        return Ok(());
    }
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        if !embedding_service::runtime_ready() {
            embedding_service::load_runtime()?;
        }
        let (title, content) = {
            let conn = db_handle
                .conn
                .lock()
                .map_err(|e| AppError::Database(e.to_string()))?;
            conn.query_row(
                "SELECT title, content FROM items WHERE id = ?1 AND deleted_at IS NULL",
                rusqlite::params![item_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .map_err(|e| AppError::Database(e.to_string()))?
        };
        embedding_service::index_item_blocking(&db_handle, &item_id, &title, &content)?;
        Ok(())
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))??;
    Ok(())
}
