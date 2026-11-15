//! WebDAV 真同步的连接配置（settings 表 + 系统凭据库）。

use serde::{Deserialize, Serialize};

use crate::db::DbState;
use crate::error::AppError;
use crate::repositories::settings_repository;
use crate::sync::webdav_transport::DEFAULT_REMOTE_DIR;

const CONFIG_KEY: &str = "quantanote-webdav-sync-config";
const CREDENTIAL_SERVICE: &str = "QuantaNote/webdav-sync";
const CREDENTIAL_ACCOUNT: &str = "webdav";

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
pub struct WebdavSyncConfig {
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub remote_dir: String,
    #[serde(default)]
    pub password_configured: bool,
    /// 自建 NAS 等场景的自签 HTTPS 证书：开启后跳过证书校验（有中间人风险，仅建议私有网络使用）
    #[serde(default)]
    pub accept_invalid_certs: bool,
}

impl WebdavSyncConfig {
    pub fn normalized_remote_dir(&self) -> String {
        let trimmed = self.remote_dir.trim().trim_matches('/');
        if trimmed.is_empty() {
            DEFAULT_REMOTE_DIR.to_string()
        } else {
            trimmed.to_string()
        }
    }
}

fn credential_entry() -> Result<keyring::Entry, AppError> {
    keyring::Entry::new(CREDENTIAL_SERVICE, CREDENTIAL_ACCOUNT)
        .map_err(|error| AppError::Io(format!("创建 WebDAV 同步凭据项失败: {}", error)))
}

pub fn load_webdav_config(db: &DbState) -> WebdavSyncConfig {
    let mut config: WebdavSyncConfig = settings_repository::get_all(db)
        .ok()
        .and_then(|map| map.get(CONFIG_KEY).cloned())
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default();
    // 凭据库是事实来源：每次读取时刷新标记
    config.password_configured = credential_entry()
        .and_then(|entry| {
            entry
                .get_password()
                .map(|p| !p.is_empty())
                .map_err(|e| AppError::Io(e.to_string()))
        })
        .unwrap_or(false);
    config
}

pub fn save_webdav_config(db: &DbState, config: &WebdavSyncConfig) -> Result<(), AppError> {
    if !config.endpoint.is_empty() {
        let url = reqwest::Url::parse(&config.endpoint)
            .map_err(|_| AppError::Validation("WebDAV 地址无效".to_string()))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(AppError::Validation(
                "WebDAV 地址必须是 http/https".to_string(),
            ));
        }
    }
    let mut stored = config.clone();
    stored.remote_dir = config.normalized_remote_dir();
    stored.password_configured = credential_entry()
        .and_then(|entry| {
            entry
                .get_password()
                .map(|p| !p.is_empty())
                .map_err(|e| AppError::Io(e.to_string()))
        })
        .unwrap_or(false);
    let json = serde_json::to_string(&stored).map_err(|e| AppError::Database(e.to_string()))?;
    let mut entries = std::collections::HashMap::new();
    entries.insert(CONFIG_KEY.to_string(), json);
    settings_repository::upsert_batch(db, &entries)
}

pub fn save_webdav_password(password: String) -> Result<(), AppError> {
    if password.is_empty() {
        return Err(AppError::Validation("WebDAV 应用密码不能为空".to_string()));
    }
    credential_entry()?
        .set_password(&password)
        .map_err(|error| AppError::Io(format!("写入 WebDAV 同步凭据库失败: {}", error)))
}

pub fn clear_webdav_password() -> Result<(), AppError> {
    match credential_entry()?.delete_credential() {
        Ok(()) => Ok(()),
        Err(error) => {
            log::debug!("WebDAV 同步凭据不存在或已清除: {}", error);
            Ok(())
        }
    }
}

pub fn load_webdav_password() -> Result<String, AppError> {
    let password = credential_entry()?
        .get_password()
        .map_err(|_| AppError::Validation("尚未配置 WebDAV 应用密码".to_string()))?;
    if password.is_empty() {
        return Err(AppError::Validation("尚未配置 WebDAV 应用密码".to_string()));
    }
    Ok(password)
}
