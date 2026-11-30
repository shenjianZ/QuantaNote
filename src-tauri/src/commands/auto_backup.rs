use tauri::State;

use crate::db::DbState;
use crate::error::AppError;
use crate::services::backup_service::{self, AutoBackupConfig, BackupFileInfo, BackupVerification};

#[tauri::command]
pub async fn get_auto_backup_config() -> Result<AutoBackupConfig, AppError> {
    // 设置页挂载即调；含 keyring"密码已配置"检查，可能秒级
    tokio::task::spawn_blocking(backup_service::load_config)
        .await
        .map_err(|e| AppError::SyncError(e.to_string()))
}

#[tauri::command]
pub async fn update_auto_backup_config(config: AutoBackupConfig) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || backup_service::update_config(config))
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn save_remote_backup_password(password: String) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || backup_service::save_remote_backup_password(password))
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn clear_remote_backup_password() -> Result<(), AppError> {
    tokio::task::spawn_blocking(backup_service::clear_remote_backup_password)
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

#[tauri::command]
pub async fn test_remote_backup() -> Result<bool, AppError> {
    tokio::task::spawn_blocking(backup_service::test_remote_backup)
        .await
        .map_err(|e| AppError::SyncError(e.to_string()))?
}

#[tauri::command]
pub async fn trigger_backup_now(db: State<'_, DbState>) -> Result<String, AppError> {
    let db = db.inner().clone();
    tokio::task::spawn_blocking(move || backup_service::trigger_backup_now(&db))
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

#[tauri::command]
pub fn get_backup_dir_path() -> Result<String, AppError> {
    backup_service::get_backup_dir_path()
}

#[tauri::command]
pub async fn list_backups() -> Result<Vec<BackupFileInfo>, AppError> {
    tokio::task::spawn_blocking(backup_service::list_backups)
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}

#[tauri::command]
pub fn delete_backup(filename: String) -> Result<(), AppError> {
    backup_service::delete_backup(filename)
}

#[tauri::command]
pub async fn verify_backup(filename: String) -> Result<BackupVerification, AppError> {
    tokio::task::spawn_blocking(move || backup_service::verify_backup(filename))
        .await
        .map_err(|e| AppError::Io(e.to_string()))?
}
