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

/// "WebDAV 同步密码是否已配置"的进程内缓存（同步设置页挂载即触发读取，
/// keyring 慢时会冻结 UI）。写入口 save/clear 负责更新。
static CONFIGURED_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<bool>>> =
    std::sync::OnceLock::new();

fn webdav_password_configured() -> bool {
    let cell = CONFIGURED_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(cached) = cell.lock() {
        if let Some(configured) = *cached {
            return configured;
        }
    }
    let configured = credential_entry()
        .and_then(|entry| {
            entry
                .get_password()
                .map(|p| !p.is_empty())
                .map_err(|e| AppError::Io(e.to_string()))
        })
        .unwrap_or(false);
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(configured);
    }
    configured
}

fn set_webdav_configured_cache(configured: bool) {
    let cell = CONFIGURED_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(configured);
    }
}

pub fn load_webdav_config(db: &DbState) -> WebdavSyncConfig {
    let mut config: WebdavSyncConfig = settings_repository::get_all(db)
        .ok()
        .and_then(|map| map.get(CONFIG_KEY).cloned())
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default();
    config.password_configured = webdav_password_configured();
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
    stored.password_configured = webdav_password_configured();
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
        .map_err(|error| AppError::Io(format!("写入 WebDAV 同步凭据库失败: {}", error)))?;
    set_webdav_configured_cache(true);
    Ok(())
}

pub fn clear_webdav_password() -> Result<(), AppError> {
    match credential_entry()?.delete_credential() {
        Ok(()) => {
            set_webdav_configured_cache(false);
            Ok(())
        }
        Err(error) => {
            log::debug!("WebDAV 同步凭据不存在或已清除: {}", error);
            set_webdav_configured_cache(false);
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

/// 快照历史条目（简化版）：仅 id 与时间，供 UI 展示"上次同步到哪了"。
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WebdavSnapshotEntry {
    pub snapshot_id: String,
    pub created_at: String,
}

/// 读取远端 meta.json 的快照清单（不下发快照内容；未配置/未同步过返回空）。
pub async fn list_webdav_snapshots(db: &DbState) -> Result<Vec<WebdavSnapshotEntry>, AppError> {
    let config = load_webdav_config(db);
    if config.endpoint.trim().is_empty() {
        return Ok(Vec::new());
    }
    let password = load_webdav_password()?;
    let store = crate::sync::webdav_transport::HttpWebDavStore::new(
        &config.endpoint,
        &config.username,
        &password,
        false,
    );
    use crate::sync::webdav_transport::WebDavStore as _;
    match store
        .get(&format!("{}/meta.json", config.normalized_remote_dir()))
        .await?
    {
        None => Ok(Vec::new()),
        Some(found) => {
            let meta: crate::sync::webdav_transport::WebdavMeta =
                serde_json::from_slice(&found.bytes)
                    .map_err(|e| AppError::SyncError(format!("meta.json 解析失败: {}", e)))?;
            Ok(meta
                .snapshots
                .iter()
                .map(|id| WebdavSnapshotEntry {
                    snapshot_id: id.clone(),
                    created_at: meta.updated_at.clone(),
                })
                .collect())
        }
    }
}
