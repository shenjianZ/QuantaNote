use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Manager};

use crate::db::DbState;
use crate::error::AppError;
use crate::services::data_io_service;
use crate::utils::paths;

#[derive(Serialize, Deserialize, Clone)]
pub struct AutoBackupConfig {
    pub enabled: bool,
    pub interval_days: u32,
    pub max_backups: u32,
    pub expire_days: u32,
    pub last_backup_at: Option<String>,
    #[serde(default)]
    pub last_backup_filename: Option<String>,
    #[serde(default)]
    pub last_backup_size: Option<u64>,
    #[serde(default)]
    pub last_backup_error: Option<String>,
    #[serde(default)]
    pub remote: RemoteBackupConfig,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct RemoteBackupConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub remote_path: String,
    pub username: String,
    pub password_configured: bool,
    pub last_upload_at: Option<String>,
    pub last_upload_filename: Option<String>,
    pub last_upload_error: Option<String>,
}

impl Default for RemoteBackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            remote_path: "quantanote/backups".to_string(),
            username: String::new(),
            password_configured: false,
            last_upload_at: None,
            last_upload_filename: None,
            last_upload_error: None,
        }
    }
}

impl std::fmt::Debug for RemoteBackupConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RemoteBackupConfig")
            .field("enabled", &self.enabled)
            .field("endpoint", &self.endpoint)
            .field("remote_path", &self.remote_path)
            .field("username", &self.username)
            .field("password_configured", &self.password_configured)
            .finish()
    }
}

#[derive(Serialize, Clone)]
pub struct BackupFileInfo {
    pub filename: String,
    pub size: u64,
    pub created_at: String,
    pub backup_type: String,
    pub verified: bool,
    pub verification_error: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct BackupVerification {
    pub filename: String,
    pub size: u64,
    pub valid: bool,
    pub checked_at: String,
    pub error: Option<String>,
}

impl Default for AutoBackupConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_days: 7,
            max_backups: 10,
            expire_days: 90,
            last_backup_at: None,
            last_backup_filename: None,
            last_backup_size: None,
            last_backup_error: None,
            remote: RemoteBackupConfig::default(),
        }
    }
}

#[derive(Clone, Copy)]
enum BackupKind {
    Automatic,
    Manual,
}

impl BackupKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::Automatic => "auto-backup",
            Self::Manual => "manual-backup",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Manual => "manual",
        }
    }
}

struct BackupArtifact {
    filename: String,
    size: u64,
}

fn backups_dir() -> PathBuf {
    paths::quantanote_dir().join("backups")
}

fn config_path() -> PathBuf {
    backups_dir().join("auto_backup.json")
}

const REMOTE_BACKUP_CREDENTIAL_SERVICE: &str = "QuantaNote/remote-backup";
const REMOTE_BACKUP_CREDENTIAL_ACCOUNT: &str = "webdav";

fn remote_backup_credential_entry() -> Result<keyring::Entry, AppError> {
    keyring::Entry::new(
        REMOTE_BACKUP_CREDENTIAL_SERVICE,
        REMOTE_BACKUP_CREDENTIAL_ACCOUNT,
    )
    .map_err(|error| AppError::Io(format!("创建 WebDAV 凭据项失败: {}", error)))
}

/// "远端备份密码是否已配置"的进程内缓存：设置页挂载即触发读取，
/// Windows keyring 慢时同步命令会冻结 UI。写入口（save/clear）负责更新缓存。
static REMOTE_CONFIGURED_CACHE: std::sync::OnceLock<std::sync::Mutex<Option<bool>>> =
    std::sync::OnceLock::new();

fn remote_password_configured() -> bool {
    let cell = REMOTE_CONFIGURED_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(cached) = cell.lock() {
        if let Some(configured) = *cached {
            return configured;
        }
    }
    let configured = remote_backup_credential_entry()
        .and_then(|entry| {
            entry
                .get_password()
                .map_err(|error| AppError::Io(error.to_string()))
        })
        .map(|password| !password.is_empty())
        .unwrap_or(false);
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(configured);
    }
    configured
}

fn set_remote_configured_cache(configured: bool) {
    let cell = REMOTE_CONFIGURED_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut guard) = cell.lock() {
        *guard = Some(configured);
    }
}

pub fn save_remote_backup_password(password: String) -> Result<(), AppError> {
    let _guard = BACKUP_RUN_LOCK
        .lock()
        .map_err(|e| AppError::Io(e.to_string()))?;
    if password.is_empty() {
        return Err(AppError::Validation("WebDAV 密码不能为空".to_string()));
    }
    remote_backup_credential_entry()?
        .set_password(&password)
        .map_err(|error| AppError::Io(format!("写入 WebDAV 凭据库失败: {}", error)))?;
    set_remote_configured_cache(true);
    Ok(())
}

pub fn clear_remote_backup_password() -> Result<(), AppError> {
    let _guard = BACKUP_RUN_LOCK
        .lock()
        .map_err(|e| AppError::Io(e.to_string()))?;
    let entry = remote_backup_credential_entry()?;
    match entry.delete_credential() {
        Ok(()) => {
            set_remote_configured_cache(false);
            Ok(())
        }
        Err(error) => {
            log::debug!("WebDAV 凭据不存在或已清除: {}", error);
            set_remote_configured_cache(false);
            Ok(())
        }
    }
}

fn load_remote_backup_password() -> Result<String, AppError> {
    let password = remote_backup_credential_entry()?
        .get_password()
        .map_err(|_| AppError::Validation("尚未配置 WebDAV 密码".to_string()))?;
    if password.is_empty() {
        return Err(AppError::Validation("尚未配置 WebDAV 密码".to_string()));
    }
    Ok(password)
}

fn validate_remote_config(config: &RemoteBackupConfig) -> Result<(), AppError> {
    if !config.enabled {
        return Ok(());
    }
    let url = reqwest::Url::parse(config.endpoint.trim())
        .map_err(|_| AppError::Validation("WebDAV 地址无效".to_string()))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(AppError::Validation(
            "WebDAV 地址必须使用 HTTP 或 HTTPS".to_string(),
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(AppError::Validation(
            "WebDAV 地址不能包含查询参数或片段".to_string(),
        ));
    }
    if config.remote_path.split('/').any(|segment| {
        segment == ".." || segment.contains('\\') || segment.chars().any(char::is_control)
    }) {
        return Err(AppError::Validation("WebDAV 远端目录无效".to_string()));
    }
    Ok(())
}

fn remote_backup_url(
    config: &RemoteBackupConfig,
    filename: Option<&str>,
) -> Result<reqwest::Url, AppError> {
    validate_remote_config(config)?;
    let mut url = reqwest::Url::parse(config.endpoint.trim())
        .map_err(|_| AppError::Validation("WebDAV 地址无效".to_string()))?;
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|_| AppError::Validation("WebDAV 地址路径无效".to_string()))?;
        for segment in config
            .remote_path
            .split('/')
            .filter(|segment| !segment.is_empty())
        {
            segments.push(segment);
        }
        if let Some(filename) = filename {
            segments.push(filename);
        }
    }
    Ok(url)
}

fn remote_client() -> Result<reqwest::blocking::Client, AppError> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|error| AppError::Io(format!("创建 WebDAV 客户端失败: {}", error)))
}

fn with_remote_auth(
    request: reqwest::blocking::RequestBuilder,
    config: &RemoteBackupConfig,
) -> Result<reqwest::blocking::RequestBuilder, AppError> {
    if config.username.trim().is_empty() {
        return Ok(request);
    }
    let password = load_remote_backup_password()?;
    Ok(request.basic_auth(&config.username, Some(password)))
}

fn upload_backup_to_remote(
    config: &RemoteBackupConfig,
    artifact: &BackupArtifact,
) -> Result<(), AppError> {
    validate_remote_config(config)?;
    let path = backups_dir().join(&artifact.filename);
    let file = std::fs::File::open(&path)
        .map_err(|error| AppError::Io(format!("读取本地备份失败: {}", error)))?;
    let client = remote_client()?;
    let request = client
        .put(remote_backup_url(config, Some(&artifact.filename))?)
        .header(reqwest::header::CONTENT_TYPE, "application/zip")
        .body(reqwest::blocking::Body::new(file));
    let response = with_remote_auth(request, config)?
        .send()
        .map_err(|error| AppError::SyncError(format!("上传 WebDAV 备份失败: {}", error)))?;
    if !response.status().is_success() {
        return Err(AppError::SyncError(format!(
            "上传 WebDAV 备份失败: HTTP {}",
            response.status().as_u16()
        )));
    }
    Ok(())
}

pub fn test_remote_backup() -> Result<bool, AppError> {
    let config = load_config();
    if !config.remote.enabled {
        return Ok(false);
    }
    validate_remote_config(&config.remote)?;
    let client = remote_client()?;
    let request = client.request(
        reqwest::Method::OPTIONS,
        remote_backup_url(&config.remote, None)?,
    );
    let response = with_remote_auth(request, &config.remote)?
        .send()
        .map_err(|error| AppError::SyncError(format!("连接 WebDAV 失败: {}", error)))?;
    Ok(response.status().is_success()
        || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED)
}

pub fn load_config() -> AutoBackupConfig {
    let path = config_path();
    let mut config = if !path.exists() {
        AutoBackupConfig::default()
    } else {
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    };
    config.remote.password_configured = remote_password_configured();
    config
}

pub fn save_config(config: &AutoBackupConfig) -> Result<(), AppError> {
    validate_remote_config(&config.remote)?;
    let dir = backups_dir();
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Io(e.to_string()))?;
    let mut persisted = config.clone();
    persisted.remote.password_configured = remote_password_configured();
    let json = serde_json::to_string_pretty(&persisted).map_err(|e| AppError::Io(e.to_string()))?;
    std::fs::write(config_path(), json).map_err(|e| AppError::Io(e.to_string()))?;
    Ok(())
}

/// 用户配置与备份状态分别更新；等待运行中的备份后保留最新状态字段。
pub fn update_config(mut config: AutoBackupConfig) -> Result<(), AppError> {
    let _guard = BACKUP_RUN_LOCK
        .lock()
        .map_err(|e| AppError::Io(e.to_string()))?;
    let current = load_config();
    preserve_backup_status(&mut config, current);
    save_config(&config)
}

fn preserve_backup_status(config: &mut AutoBackupConfig, current: AutoBackupConfig) {
    config.last_backup_at = current.last_backup_at;
    config.last_backup_filename = current.last_backup_filename;
    config.last_backup_size = current.last_backup_size;
    config.last_backup_error = current.last_backup_error;
    config.remote.last_upload_at = current.remote.last_upload_at;
    config.remote.last_upload_filename = current.remote.last_upload_filename;
    config.remote.last_upload_error = current.remote.last_upload_error;
}

fn sanitize_filename(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect()
}

fn should_backup(config: &AutoBackupConfig) -> bool {
    if !config.enabled {
        return false;
    }
    match &config.last_backup_at {
        None => true,
        Some(last) => {
            let Ok(last_time) = chrono::DateTime::parse_from_rfc3339(last) else {
                return true;
            };
            let last_utc = last_time.with_timezone(&chrono::Utc);
            let elapsed = chrono::Utc::now() - last_utc;
            elapsed.num_days() >= config.interval_days as i64
        }
    }
}

fn do_backup(db: &DbState, kind: BackupKind) -> Result<BackupArtifact, AppError> {
    let dir = backups_dir();
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Io(e.to_string()))?;

    let now = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S").to_string();
    let unique_suffix = uuid::Uuid::new_v4().simple().to_string();
    let filename = format!("{}-{}-{}.zip", kind.prefix(), now, &unique_suffix[..8]);
    let dest = dir.join(&filename);
    let temp = dir.join(format!(".{}.{}.tmp", filename, uuid::Uuid::new_v4()));

    let result = (|| {
        data_io_service::create_backup_zip(db, &temp)?;
        data_io_service::verify_backup_zip(&temp)?;
        let size = std::fs::metadata(&temp)
            .map_err(|e| AppError::Io(format!("读取备份大小失败: {}", e)))?
            .len();
        std::fs::rename(&temp, &dest).map_err(|e| AppError::Io(format!("保存备份失败: {}", e)))?;

        Ok(BackupArtifact { filename, size })
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }

    result
}

fn cleanup_old_backups(config: &AutoBackupConfig) {
    let dir = backups_dir();
    if !dir.exists() {
        return;
    }

    let mut files: Vec<(PathBuf, std::fs::Metadata)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let filename = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if path.extension().map_or(false, |e| e == "zip")
                && is_automatic_backup_filename(filename)
            {
                if let Ok(meta) = path.metadata() {
                    files.push((path, meta));
                }
            }
        }
    }

    files.sort_by(|a, b| {
        b.1.modified()
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
            .cmp(&a.1.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH))
    });

    if files.len() > config.max_backups as usize {
        for (path, _) in files.iter().skip(config.max_backups as usize) {
            let _ = std::fs::remove_file(path);
        }
    }

    let expire_duration = Duration::from_secs(config.expire_days as u64 * 86400);
    let now = std::time::SystemTime::now();
    for (path, meta) in &files {
        if let Ok(modified) = meta.modified() {
            if now.duration_since(modified).unwrap_or(Duration::ZERO) > expire_duration {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn is_automatic_backup_filename(filename: &str) -> bool {
    filename.starts_with("auto-backup-") || filename.starts_with("backup-")
}

fn backup_path(filename: &str) -> Result<PathBuf, AppError> {
    let safe_name = sanitize_filename(filename);
    if safe_name != filename || !filename.ends_with(".zip") {
        return Err(AppError::Validation("备份文件名无效".to_string()));
    }
    Ok(backups_dir().join(safe_name))
}

fn mark_backup_success(config: &mut AutoBackupConfig, artifact: &BackupArtifact) {
    config.last_backup_at = Some(chrono::Utc::now().to_rfc3339());
    config.last_backup_filename = Some(artifact.filename.clone());
    config.last_backup_size = Some(artifact.size);
    config.last_backup_error = None;
}

fn mark_backup_failure(config: &mut AutoBackupConfig, error: &AppError) {
    config.last_backup_error = Some(error.to_string());
}

fn mark_remote_success(config: &mut AutoBackupConfig, artifact: &BackupArtifact) {
    config.remote.last_upload_at = Some(chrono::Utc::now().to_rfc3339());
    config.remote.last_upload_filename = Some(artifact.filename.clone());
    config.remote.last_upload_error = None;
}

fn mark_remote_failure(config: &mut AutoBackupConfig, error: &AppError) {
    config.remote.last_upload_error = Some(error.to_string());
}

static BACKUP_RUN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn run_auto_backup(db: &DbState) {
    let Ok(_guard) = BACKUP_RUN_LOCK.try_lock() else {
        log::info!("已有备份任务正在运行，跳过本次自动备份");
        return;
    };
    let mut config = load_config();
    if !should_backup(&config) {
        return;
    }

    match do_backup(db, BackupKind::Automatic) {
        Ok(artifact) => {
            mark_backup_success(&mut config, &artifact);
            if config.remote.enabled {
                match upload_backup_to_remote(&config.remote, &artifact) {
                    Ok(()) => mark_remote_success(&mut config, &artifact),
                    Err(error) => {
                        mark_remote_failure(&mut config, &error);
                        log::warn!("自动备份远端上传失败: {}", error);
                    }
                }
            }
            let _ = save_config(&config);
            cleanup_old_backups(&config);
            log::info!("自动备份完成");
        }
        Err(e) => {
            mark_backup_failure(&mut config, &e);
            let _ = save_config(&config);
            log::warn!("自动备份失败: {}", e);
        }
    }
}

pub fn start_backup_scheduler(app: &AppHandle) {
    let app_handle = app.clone();

    // 移动端使用较短的检查间隔，避免被系统杀死
    #[cfg(mobile)]
    let check_interval = Duration::from_secs(900); // 15 分钟
    #[cfg(not(mobile))]
    let check_interval = Duration::from_secs(3600); // 1 小时

    std::thread::spawn(move || loop {
        std::thread::sleep(check_interval);
        if let Some(db) = app_handle.try_state::<DbState>() {
            run_auto_backup(&db);
        }
    });
}

pub fn trigger_backup_now(db: &DbState) -> Result<String, AppError> {
    let _guard = BACKUP_RUN_LOCK
        .try_lock()
        .map_err(|_| AppError::Validation("备份任务正在进行中".to_string()))?;
    let mut config = load_config();
    match do_backup(db, BackupKind::Manual) {
        Ok(artifact) => {
            mark_backup_success(&mut config, &artifact);
            if config.remote.enabled {
                if let Err(error) = upload_backup_to_remote(&config.remote, &artifact) {
                    mark_remote_failure(&mut config, &error);
                    let _ = save_config(&config);
                    return Err(error);
                }
                mark_remote_success(&mut config, &artifact);
            }
            save_config(&config)?;
            Ok(artifact.filename)
        }
        Err(e) => {
            mark_backup_failure(&mut config, &e);
            let _ = save_config(&config);
            Err(e)
        }
    }
}

pub fn get_backup_dir_path() -> Result<String, AppError> {
    Ok(backups_dir().to_string_lossy().to_string())
}

pub fn list_backups() -> Result<Vec<BackupFileInfo>, AppError> {
    let dir = backups_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let mut files: Vec<BackupFileInfo> = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| AppError::Io(e.to_string()))? {
        let entry = entry.map_err(|e| AppError::Io(e.to_string()))?;
        let path = entry.path();
        if path.extension().map_or(false, |e| e == "zip") {
            let meta = path.metadata().map_err(|e| AppError::Io(e.to_string()))?;
            let filename = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let created_at = meta
                .modified()
                .ok()
                .and_then(|t| {
                    let datetime: chrono::DateTime<chrono::Local> = t.into();
                    Some(datetime.format("%Y-%m-%d %H:%M:%S").to_string())
                })
                .unwrap_or_default();

            let verification_error = match data_io_service::verify_backup_zip(&path) {
                Ok(()) => None,
                Err(error) => Some(error.to_string()),
            };
            let backup_type = if filename.starts_with("manual-backup-") {
                BackupKind::Manual.label()
            } else {
                BackupKind::Automatic.label()
            };

            files.push(BackupFileInfo {
                filename,
                size: meta.len(),
                created_at,
                backup_type: backup_type.to_string(),
                verified: verification_error.is_none(),
                verification_error,
            });
        }
    }

    files.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    Ok(files)
}

pub fn delete_backup(filename: String) -> Result<(), AppError> {
    let safe_name = sanitize_filename(&filename);
    if safe_name != filename {
        return Err(AppError::Validation("文件名无效".to_string()));
    }
    let path = backups_dir().join(&safe_name);
    if !path.exists() {
        return Err(AppError::NotFound("备份文件不存在".to_string()));
    }
    std::fs::remove_file(&path).map_err(|e| AppError::Io(e.to_string()))?;
    Ok(())
}

pub fn verify_backup(filename: String) -> Result<BackupVerification, AppError> {
    let path = backup_path(&filename)?;
    let size = std::fs::metadata(&path)
        .map_err(|_| AppError::NotFound("备份文件不存在".to_string()))?
        .len();
    let error = data_io_service::verify_backup_zip(&path)
        .err()
        .map(|error| error.to_string());

    Ok(BackupVerification {
        filename,
        size,
        valid: error.is_none(),
        checked_at: chrono::Utc::now().to_rfc3339(),
        error,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn configuration_update_preserves_new_backup_status() {
        let mut changed = super::AutoBackupConfig::default();
        changed.enabled = true;
        let mut current = super::AutoBackupConfig::default();
        current.last_backup_filename = Some("latest.zip".into());
        current.remote.last_upload_error = Some("offline".into());
        super::preserve_backup_status(&mut changed, current);
        assert!(changed.enabled);
        assert_eq!(changed.last_backup_filename.as_deref(), Some("latest.zip"));
        assert_eq!(changed.remote.last_upload_error.as_deref(), Some("offline"));
    }
    #[test]
    fn manual_backup_rejects_overlapping_run() {
        let db = crate::test_support::test_db();
        let _guard = super::BACKUP_RUN_LOCK.lock().unwrap();
        assert!(super::trigger_backup_now(&db).is_err());
    }
    use super::*;

    #[test]
    fn legacy_config_gets_new_status_defaults() {
        let config: AutoBackupConfig = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "interval_days": 7,
            "max_backups": 10,
            "expire_days": 90,
            "last_backup_at": null,
        }))
        .expect("deserialize legacy config");

        assert!(config.last_backup_filename.is_none());
        assert!(config.last_backup_size.is_none());
        assert!(config.last_backup_error.is_none());
    }

    #[test]
    fn manual_backups_are_not_removed_by_automatic_cleanup() {
        let data_dir = crate::test_support::unique_temp_dir("backup-cleanup");
        let _guard = crate::test_support::lock_test_data_dir(&data_dir);
        let dir = backups_dir();
        std::fs::create_dir_all(&dir).expect("create backup dir");
        let automatic = dir.join("auto-backup-old.zip");
        let legacy = dir.join("backup-legacy.zip");
        let manual = dir.join("manual-backup-important.zip");
        std::fs::write(&automatic, b"automatic").expect("write automatic backup");
        std::fs::write(&legacy, b"legacy").expect("write legacy backup");
        std::fs::write(&manual, b"manual").expect("write manual backup");

        cleanup_old_backups(&AutoBackupConfig {
            max_backups: 0,
            expire_days: 365,
            ..AutoBackupConfig::default()
        });

        assert!(!automatic.exists());
        assert!(!legacy.exists());
        assert!(manual.exists());
    }

    #[test]
    fn backup_is_verified_before_atomic_rename() {
        let data_dir = crate::test_support::unique_temp_dir("backup-atomic");
        let _guard = crate::test_support::lock_test_data_dir(&data_dir);
        let db = crate::test_support::test_db();

        let artifact = do_backup(&db, BackupKind::Manual).expect("create manual backup");
        assert!(artifact.filename.starts_with("manual-backup-"));
        assert!(artifact.size > 0);
        assert!(backups_dir().join(&artifact.filename).is_file());
        data_io_service::verify_backup_zip(&backups_dir().join(&artifact.filename))
            .expect("renamed backup should remain verifiable");

        let temp_files = std::fs::read_dir(backups_dir())
            .expect("read backup dir")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(temp_files, 0);
    }
}
