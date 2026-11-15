use tauri::State;

use crate::db::DbState;
use crate::error::AppError;
use crate::services::data_io_service::{self, ExportOptions, ExportSizeEstimate, ImportOptions};
use crate::services::markdown_io_service::{self, MarkdownExportOptions, MarkdownExportSummary};

#[tauri::command]
pub fn export_data(db: State<'_, DbState>) -> Result<String, AppError> {
    data_io_service::export_data(&db)
}

#[tauri::command]
pub fn import_data(db: State<'_, DbState>, json: String) -> Result<(), AppError> {
    data_io_service::import_data(&db, json)
}

#[tauri::command]
pub fn save_to_file(path: String, content: String) -> Result<(), AppError> {
    data_io_service::save_to_file(path, content)
}

#[tauri::command]
pub fn save_binary_file(path: String, bytes: Vec<u8>) -> Result<(), AppError> {
    data_io_service::save_binary_file(path, bytes)
}

#[tauri::command]
pub fn read_from_file(path: String) -> Result<String, AppError> {
    data_io_service::read_from_file(path)
}

#[tauri::command]
pub fn get_export_size_estimate(db: State<'_, DbState>) -> Result<ExportSizeEstimate, AppError> {
    data_io_service::get_export_size_estimate(&db)
}

#[tauri::command]
pub fn export_data_zip(
    path: String,
    options: ExportOptions,
    db: State<'_, DbState>,
) -> Result<(), AppError> {
    data_io_service::export_data_zip(&db, &path, &options)
}

#[tauri::command]
pub fn export_data_zip_to_default(
    options: ExportOptions,
    db: State<'_, DbState>,
) -> Result<String, AppError> {
    data_io_service::export_data_zip_to_default(&db, &options)
}

#[tauri::command]
pub fn import_data_zip(
    path: String,
    options: ImportOptions,
    db: State<'_, DbState>,
) -> Result<(), AppError> {
    data_io_service::import_data_zip(&db, &path, &options)
}

#[tauri::command]
pub fn import_data_zip_bytes(
    data: Vec<u8>,
    options: ImportOptions,
    db: State<'_, DbState>,
) -> Result<(), AppError> {
    data_io_service::import_data_zip_bytes(&db, data, &options)
}

#[tauri::command]
pub async fn export_markdown_zip(
    path: String,
    options: MarkdownExportOptions,
    db: State<'_, DbState>,
) -> Result<MarkdownExportSummary, AppError> {
    // 大库导出含大量 IO/压缩，放 blocking 线程池避免冻结 UI（同步命令默认在主线程执行）
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || {
        markdown_io_service::export_markdown_zip(&db_handle, &path, &options, None)
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}

/// 批量导出所选笔记为 Markdown ZIP（含附件，回收站笔记自动排除）。
#[tauri::command]
pub async fn export_selected_markdown_zip(
    item_ids: Vec<String>,
    path: String,
    options: MarkdownExportOptions,
    db: State<'_, DbState>,
) -> Result<MarkdownExportSummary, AppError> {
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || {
        markdown_io_service::export_markdown_zip(&db_handle, &path, &options, Some(&item_ids))
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}

#[tauri::command]
pub async fn export_markdown_zip_to_default(
    options: MarkdownExportOptions,
    db: State<'_, DbState>,
) -> Result<String, AppError> {
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || {
        markdown_io_service::export_markdown_zip_to_default(&db_handle, &options)
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}

#[tauri::command]
pub async fn export_note_pdf(
    item_id: String,
    path: String,
    db: State<'_, DbState>,
) -> Result<(), AppError> {
    // typst 编译（字体扫描 + 排版）耗时秒级且 CPU 密集，必须放 blocking 线程池，
    // 否则同步命令在主线程执行会冻结整个 UI。
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || {
        crate::services::pdf_service::export_note_pdf_blocking(&db_handle, &item_id, &path)
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}

/// 单篇笔记导出 Markdown：附件复制到 <md 同名>_assets/ 并重写引用（blocking 线程执行）。
#[tauri::command]
pub async fn export_note_markdown(
    item_id: String,
    path: String,
    include_frontmatter: Option<bool>,
    db: State<'_, DbState>,
) -> Result<markdown_io_service::MarkdownExportSummary, AppError> {
    let db_handle = db.inner().clone();
    tokio::task::spawn_blocking(move || {
        markdown_io_service::export_note_markdown(
            &db_handle,
            &item_id,
            &path,
            include_frontmatter.unwrap_or(true),
        )
    })
    .await
    .map_err(|e| AppError::SyncError(e.to_string()))?
}
