use std::collections::HashMap;

use tauri::State;

use crate::db::DbState;
use crate::error::AppError;
use crate::services::settings_service;

#[tauri::command]
pub async fn load_all_settings(
    db: State<'_, DbState>,
) -> Result<HashMap<String, String>, AppError> {
    let db = db.inner().clone();
    tokio::task::spawn_blocking(move || settings_service::load_all_settings(&db))
        .await
        .map_err(|e| AppError::Database(e.to_string()))?
}

#[tauri::command]
pub async fn save_settings(
    db: State<'_, DbState>,
    settings: HashMap<String, String>,
) -> Result<(), AppError> {
    let db = db.inner().clone();
    tokio::task::spawn_blocking(move || settings_service::save_settings(&db, settings))
        .await
        .map_err(|e| AppError::Database(e.to_string()))?
}
