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
            },
        );
    }
    result
}

#[tauri::command]
pub async fn rebuild_embeddings(db: State<'_, DbState>, app: AppHandle) -> Result<usize, AppError> {
    let db_handle = db.inner().clone();
    let emitter = app.clone();
    let indexed = tokio::task::spawn_blocking(move || {
        embedding_service::rebuild_all_blocking(&db_handle, |current, total| {
            let _ = emitter.emit(
                PROGRESS_EVENT,
                EmbeddingProgress {
                    phase: "indexing".to_string(),
                    filename: String::new(),
                    current,
                    total,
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
            current: indexed,
            total: indexed,
        },
    );
    Ok(indexed)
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
