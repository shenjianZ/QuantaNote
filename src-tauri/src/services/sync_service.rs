use crate::db::DbState;
use crate::error::AppError;
use crate::models::sync::*;
use crate::sync::state::SyncStateManager;
use sha2::{Digest, Sha256};
use std::sync::{Mutex, OnceLock};

const SYNC_CONFIG_KEY: &str = "quantanote-sync-config";
const SYNC_QUEUE_STATUS_KEY: &str = "quantanote-sync-queue-status";
const SYNC_CREDENTIAL_SERVICE: &str = "com.quantanote.sync";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SyncCredentials {
    access_token: String,
    refresh_token: String,
}

pub struct SyncOutput {
    pub result: SyncResult,
    pub pending_state: Option<PendingSyncState>,
    /// 本次拉取应用后受影响的笔记 id（联动向量索引；冲突暂停时为空）。
    pub pulled_item_ids: Vec<String>,
}

fn sanitize_sync_component(value: &str, fallback: &str) -> String {
    let sanitized: String = value
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized == "." || sanitized == ".." {
        fallback.to_string()
    } else {
        sanitized
    }
}

fn credential_account(config: &SyncConfig) -> String {
    let mut hasher = Sha256::new();
    hasher.update(config.server_url.trim_end_matches('/').as_bytes());
    hasher.update([0]);
    hasher.update(config.user_id.as_bytes());
    format!("sync-{:x}", hasher.finalize())
}

fn credential_entry(config: &SyncConfig) -> Result<keyring::Entry, AppError> {
    keyring::Entry::new(SYNC_CREDENTIAL_SERVICE, &credential_account(config))
        .map_err(|e| AppError::Io(format!("创建系统凭据项失败: {}", e)))
}

/// 系统凭据库读取的进程内缓存。
///
/// Windows Credential Manager 的 get_password 在部分环境（杀软挂钩/漫游配置）下耗秒级，
/// 而同步设置页每次挂载都会触发读取并阻塞主线程。凭据只在本进程的 store/clear 两个
/// 入口变更，因此缓存 (account, 凭据) 键值对、写入口负责更新即可保证一致性。
static SYNC_CREDENTIALS_CACHE: OnceLock<Mutex<Option<(String, Option<SyncCredentials>)>>> =
    OnceLock::new();

fn credentials_cache_cell() -> &'static Mutex<Option<(String, Option<SyncCredentials>)>> {
    SYNC_CREDENTIALS_CACHE.get_or_init(|| Mutex::new(None))
}

fn cache_sync_credentials(account: &str, credentials: Option<SyncCredentials>) {
    if let Ok(mut guard) = credentials_cache_cell().lock() {
        *guard = Some((account.to_string(), credentials));
    }
}

fn store_sync_credentials(
    config: &SyncConfig,
    access_token: &str,
    refresh_token: &str,
) -> Result<(), AppError> {
    if config.server_url.trim().is_empty() || config.user_id.trim().is_empty() {
        return Err(AppError::Validation(
            "保存同步凭据前必须设置服务器和用户标识".to_string(),
        ));
    }
    let entry = credential_entry(config)?;
    let credentials = serde_json::to_string(&SyncCredentials {
        access_token: access_token.to_string(),
        refresh_token: refresh_token.to_string(),
    })
    .map_err(|e| AppError::Io(format!("序列化同步凭据失败: {}", e)))?;
    entry
        .set_password(&credentials)
        .map_err(|e| AppError::Io(format!("写入系统凭据库失败: {}", e)))?;
    cache_sync_credentials(
        &credential_account(config),
        Some(SyncCredentials {
            access_token: access_token.to_string(),
            refresh_token: refresh_token.to_string(),
        }),
    );
    Ok(())
}

fn load_sync_credentials(config: &SyncConfig) -> Option<SyncCredentials> {
    if config.server_url.trim().is_empty() || config.user_id.trim().is_empty() {
        return None;
    }
    let account = credential_account(config);
    // 缓存命中（账号一致）直接返回，避免同步设置页挂载时的秒级 keyring 阻塞
    if let Ok(guard) = credentials_cache_cell().lock() {
        if let Some((cached_account, cached)) = guard.as_ref() {
            if cached_account == &account {
                return cached.clone();
            }
        }
    }
    let entry = match credential_entry(config) {
        Ok(entry) => entry,
        Err(error) => {
            log::warn!("无法创建同步凭据项: {}", error);
            return None;
        }
    };
    let credentials = match entry.get_password() {
        Ok(value) => match serde_json::from_str::<SyncCredentials>(&value) {
            Ok(credentials)
                if !credentials.access_token.is_empty()
                    || !credentials.refresh_token.is_empty() =>
            {
                Some(credentials)
            }
            Ok(_) => None,
            Err(error) => {
                log::warn!("系统同步凭据格式无效: {}", error);
                None
            }
        },
        Err(error) => {
            log::debug!("未读取到系统同步凭据: {}", error);
            None
        }
    };
    cache_sync_credentials(&account, credentials.clone());
    credentials
}

pub fn clear_sync_credentials(config: &SyncConfig) -> Result<(), AppError> {
    if config.server_url.trim().is_empty() || config.user_id.trim().is_empty() {
        return Ok(());
    }
    let entry = credential_entry(config)?;
    match entry.delete_credential() {
        Ok(()) => {
            cache_sync_credentials(&credential_account(config), None);
            Ok(())
        }
        Err(error) => {
            log::debug!("系统同步凭据不存在或已清除: {}", error);
            cache_sync_credentials(&credential_account(config), None);
            Ok(())
        }
    }
}

fn read_persisted_sync_config(db: &DbState) -> Option<String> {
    let conn = db.conn.lock().ok()?;
    match conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![SYNC_CONFIG_KEY],
        |row| row.get::<_, String>(0),
    ) {
        Ok(value) => Some(value),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(error) => {
            log::warn!("读取同步配置失败: {}", error);
            None
        }
    }
}

fn persist_sync_config_without_tokens(db: &DbState, config: &SyncConfig) -> Result<(), AppError> {
    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let json = serde_json::to_string(config).map_err(|e| AppError::Io(e.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        rusqlite::params![SYNC_CONFIG_KEY, json],
    )
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub fn load_sync_config(db: &DbState) -> SyncConfig {
    let Some(json_str) = read_persisted_sync_config(db) else {
        return SyncConfig::default();
    };

    let raw_value = serde_json::from_str::<serde_json::Value>(&json_str).ok();
    let mut config = serde_json::from_str::<SyncConfig>(&json_str).unwrap_or_else(|error| {
        log::warn!("解析同步配置失败: {}", error);
        SyncConfig::default()
    });

    // 从旧版本 SQLite 配置迁移 token，并立即擦除明文副本。
    let legacy_credentials = raw_value.as_ref().and_then(|value| {
        let access = value
            .get("access_token")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let refresh = value
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if access.is_empty() && refresh.is_empty() {
            None
        } else {
            Some((access.to_string(), refresh.to_string()))
        }
    });
    if let Some((access, refresh)) = legacy_credentials {
        if let Err(error) = store_sync_credentials(&config, &access, &refresh) {
            log::warn!("迁移旧版同步凭据失败，将要求重新登录: {}", error);
        }
        if let Err(error) = persist_sync_config_without_tokens(db, &config) {
            log::warn!("清理旧版同步配置中的明文凭据失败: {}", error);
        }
    }

    if let Some(credentials) = load_sync_credentials(&config) {
        config.access_token = credentials.access_token;
        config.refresh_token = credentials.refresh_token;
        config.authenticated = true;
    } else {
        config.access_token.clear();
        config.refresh_token.clear();
        config.authenticated = false;
    }
    config
}

pub fn save_sync_config(db: &DbState, config: &SyncConfig) -> Result<(), AppError> {
    if !config.access_token.is_empty() || !config.refresh_token.is_empty() {
        store_sync_credentials(config, &config.access_token, &config.refresh_token)?;
    }
    persist_sync_config_without_tokens(db, config)
}

pub fn load_sync_queue_status(db: &DbState) -> SyncQueueStatus {
    let Ok(conn) = db.conn.lock() else {
        return SyncQueueStatus::default();
    };
    let value: String = match conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        rusqlite::params![SYNC_QUEUE_STATUS_KEY],
        |row| row.get(0),
    ) {
        Ok(value) => value,
        Err(rusqlite::Error::QueryReturnedNoRows) => return SyncQueueStatus::default(),
        Err(error) => {
            log::warn!("读取同步队列状态失败: {}", error);
            return SyncQueueStatus::default();
        }
    };
    serde_json::from_str(&value).unwrap_or_else(|error| {
        log::warn!("解析同步队列状态失败: {}", error);
        SyncQueueStatus::default()
    })
}

pub fn save_sync_queue_status(db: &DbState, queue: &SyncQueueStatus) -> Result<(), AppError> {
    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let value = serde_json::to_string(queue).map_err(|e| AppError::Io(e.to_string()))?;
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        rusqlite::params![SYNC_QUEUE_STATUS_KEY, value],
    )
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub fn enqueue_sync(db: &DbState) -> Result<SyncQueueStatus, AppError> {
    let mut queue = load_sync_queue_status(db);
    queue.queued = true;
    queue.next_retry_at = None;
    queue.last_error = None;
    save_sync_queue_status(db, &queue)?;
    Ok(queue)
}

pub fn record_sync_failure(db: &DbState, error: String) -> Result<SyncQueueStatus, AppError> {
    let mut queue = load_sync_queue_status(db);
    queue.queued = true;
    queue.retry_count = queue.retry_count.saturating_add(1);
    let exponent = queue.retry_count.saturating_sub(1).min(5);
    let delay_minutes = 1u64 << exponent;
    queue.next_retry_at =
        Some((chrono::Utc::now() + chrono::Duration::minutes(delay_minutes as i64)).to_rfc3339());
    queue.last_error = Some(error);
    save_sync_queue_status(db, &queue)?;
    Ok(queue)
}

pub fn clear_sync_queue(db: &DbState) -> Result<SyncQueueStatus, AppError> {
    let mut queue = load_sync_queue_status(db);
    queue.queued = false;
    queue.retry_count = 0;
    queue.next_retry_at = None;
    queue.last_error = None;
    save_sync_queue_status(db, &queue)?;
    Ok(queue)
}

pub fn set_sync_paused(db: &DbState, paused: bool) -> Result<SyncQueueStatus, AppError> {
    let mut queue = load_sync_queue_status(db);
    queue.paused = paused;
    if !paused {
        queue.next_retry_at = None;
        queue.last_error = None;
    }
    save_sync_queue_status(db, &queue)?;
    Ok(queue)
}

pub async fn run_sync_with_transport(
    transport: &impl crate::sync::transport::SyncTransportApi,
    state_manager: &SyncStateManager,
    config: &SyncConfig,
    db: &DbState,
) -> Result<SyncOutput, AppError> {
    use crate::sync::diff::{collect_local_records, compute_diff};
    use crate::sync::{load_baseline_map, save_baseline_map};

    let _ = state_manager.set_status(SyncStatus::Preparing);

    let remote_snapshot = transport.get_latest_snapshot().await?;

    let _ = state_manager.set_progress("计算本地数据", 0, 1);
    let local_records = collect_local_records(db)?;

    let remote_metas = if let Some(ref snapshot) = remote_snapshot {
        transport
            .get_snapshot_records(&snapshot.snapshot_id)
            .await?
    } else {
        Vec::new()
    };

    let baseline_map = load_baseline_map(db)?;

    let _ = state_manager.set_progress("比对差异", 0, 1);
    let diff_result = compute_diff(
        &local_records,
        &remote_metas,
        &baseline_map,
        &config.conflict_resolution,
    );

    let remote_records =
        if config.conflict_resolution == "manual" && !diff_result.conflicts.is_empty() {
            Some(transport.pull_records(None).await?.records)
        } else {
            None
        };

    if !diff_result.conflicts.is_empty() {
        log::warn!(
            "检测到 {} 条冲突记录，策略: {}",
            diff_result.conflicts.len(),
            config.conflict_resolution
        );
        for conflict in &diff_result.conflicts {
            log::info!(
                "冲突: {} (表: {}) → {:?}",
                conflict.record_id,
                conflict.table_name,
                conflict.resolution
            );
        }
    }

    let mut result = SyncResult {
        pushed: 0,
        pulled: 0,
        skipped: diff_result.unchanged,
        conflicts: diff_result.conflicts.len() as u32,
        pending_conflicts: None,
        attachments_uploaded: 0,
        attachments_downloaded: 0,
        snapshot_id: String::new(),
    };

    if config.conflict_resolution == "manual" && !diff_result.conflicts.is_empty() {
        let conflict_infos: Vec<ConflictInfo> = diff_result
            .conflicts
            .iter()
            .map(|c| {
                let remote = remote_records
                    .as_ref()
                    .and_then(|records| {
                        records.iter().find(|record| {
                            record.table_name == c.table_name && record.record_id == c.record_id
                        })
                    })
                    .ok_or_else(|| {
                        AppError::SyncError(format!(
                            "无法读取远端冲突记录: {}:{}",
                            c.table_name, c.record_id
                        ))
                    })?;
                Ok(ConflictInfo {
                    record_id: c.record_id.clone(),
                    table_name: c.table_name.clone(),
                    local_data: c.local_record.data.clone(),
                    remote_data: remote.data.clone(),
                    local_updated_at: c.local_record.updated_at.clone(),
                    remote_updated_at: remote.updated_at.clone(),
                    content_hash: c.local_record.content_hash.clone(),
                    remote_content_hash: remote.content_hash.clone(),
                })
            })
            .collect::<Result<_, AppError>>()?;

        result.pending_conflicts = Some(conflict_infos.clone());
        result.skipped = diff_result.unchanged;
        let _ = state_manager.set_completed();
        return Ok(SyncOutput {
            result,
            pending_state: Some(PendingSyncState {
                pushed_records: Vec::new(),
                conflicts: conflict_infos,
                to_push: diff_result.to_push,
                to_pull: diff_result.to_pull,
            }),
            pulled_item_ids: Vec::new(),
        });
    }

    let mut pushed_records: Vec<PushedRecord> = Vec::new();
    if !diff_result.to_push.is_empty() {
        let _ = state_manager.set_status(SyncStatus::Pushing);
        let total = diff_result.to_push.len() as u32;
        let _ = state_manager.set_progress("推送记录", 0, total);

        pushed_records = diff_result
            .to_push
            .iter()
            .map(|r| PushedRecord {
                record_id: r.record_id.clone(),
                table_name: r.table_name.clone(),
            })
            .collect();
        let push_result = transport.push_records(diff_result.to_push).await?;
        result.pushed = push_result.accepted.len() as u32;
    }

    let mut pulled_item_ids = Vec::new();
    if !diff_result.to_pull.is_empty() {
        let _ = state_manager.set_status(SyncStatus::Pulling);
        let total = diff_result.to_pull.len() as u32;
        let _ = state_manager.set_progress("拉取记录", 0, total);

        let pull_result = transport
            .pull_records(config.last_snapshot_id.as_deref())
            .await?;

        pulled_item_ids = apply_pulled_records(&pull_result.records, db)?;
        result.pulled = pull_result.records.len() as u32;
    }

    if config.sync_attachments {
        let _ = state_manager.set_status(SyncStatus::SyncingAttachments);
        sync_attachments_upload(transport, state_manager, &mut result, db).await?;
    }

    let attachment_metas = if config.sync_attachments {
        collect_attachment_metas_for_commit(db)?
    } else {
        vec![]
    };

    let _ = state_manager.set_progress("提交同步", 0, 1);
    let commit_result = transport
        .commit_sync(pushed_records, attachment_metas, config.sync_attachments)
        .await?;
    result.snapshot_id = commit_result.snapshot_id;

    if config.sync_attachments {
        let sid = result.snapshot_id.clone();
        sync_attachments_download(transport, state_manager, &mut result, db, &sid).await?;
    }

    let final_records = collect_local_records(db)?;
    save_baseline_map(db, &final_records, &result.snapshot_id)?;

    let _ = state_manager.set_completed();
    Ok(SyncOutput {
        result,
        pending_state: None,
        pulled_item_ids,
    })
}

pub async fn sync_attachments_upload(
    transport: &impl crate::sync::transport::SyncTransportApi,
    state_manager: &SyncStateManager,
    result: &mut SyncResult,
    db: &DbState,
) -> Result<(), AppError> {
    let attachments = collect_local_attachments(db)?;
    let local_hashes: Vec<String> = attachments.iter().map(|a| a.1.clone()).collect();

    let diff = transport.diff_attachments(local_hashes).await?;
    let remote_attachment_ids: std::collections::HashSet<&str> = diff
        .remote_attachments
        .iter()
        .map(|a| a.attachment_id.as_str())
        .collect();

    let total = attachments
        .iter()
        .filter(|(_, hash, _, attachment_id, _, _, _)| {
            diff.missing.contains(hash) || !remote_attachment_ids.contains(attachment_id.as_str())
        })
        .count() as u32;

    if total == 0 {
        return Ok(());
    }

    let _ = state_manager.set_status(SyncStatus::SyncingAttachments);
    let _ = state_manager.set_progress("上传附件", 0, total);
    let mut completed = 0;

    for (_path, hash, data, attachment_id, item_id, filename, mime_type) in &attachments {
        if diff.missing.contains(hash) || !remote_attachment_ids.contains(attachment_id.as_str()) {
            transport
                .upload_attachment_resumable(
                    attachment_id,
                    item_id,
                    filename,
                    mime_type,
                    hash,
                    "pending",
                    data.clone(),
                )
                .await?;
            result.attachments_uploaded += 1;
            completed += 1;
            let _ = state_manager.set_progress("上传附件", completed, total);
        }
    }

    Ok(())
}

pub async fn sync_attachments_download(
    transport: &impl crate::sync::transport::SyncTransportApi,
    state_manager: &SyncStateManager,
    result: &mut SyncResult,
    db: &DbState,
    _snapshot_id: &str,
) -> Result<(), AppError> {
    use crate::repositories::attachment_repository;
    use crate::services::data_io_service::resolve_safe_attachment_path;
    use crate::sync::diff::compute_file_hash;
    use crate::utils::paths;

    let attachments = collect_local_attachments(db)?;
    let local_hashes: Vec<String> = attachments.iter().map(|a| a.1.clone()).collect();
    let diff = transport.diff_attachments(local_hashes).await?;
    let total = diff.remote_attachments.len() as u32;
    let mut completed = 0;

    if total > 0 {
        let _ = state_manager.set_status(SyncStatus::SyncingAttachments);
        let _ = state_manager.set_progress("下载附件", 0, total);
    }

    for remote in &diff.remote_attachments {
        let local_info: Option<(String, bool)> = {
            let conn = db
                .conn
                .lock()
                .map_err(|e| AppError::Database(e.to_string()))?;
            let existing_path: Option<String> = conn
                .query_row(
                    "SELECT file_path FROM attachments WHERE id = ?1",
                    rusqlite::params![remote.attachment_id],
                    |row| row.get(0),
                )
                .ok();
            match existing_path {
                Some(file_path) => {
                    let full_path =
                        resolve_safe_attachment_path(&paths::quantanote_dir(), &file_path)?;
                    Some((file_path, full_path.exists()))
                }
                None => None,
            }
        };

        let (target_path, has_local_row) = match &local_info {
            Some((file_path, true)) => {
                let full_path = resolve_safe_attachment_path(&paths::quantanote_dir(), file_path)?;
                let local_data = std::fs::read(&full_path).unwrap_or_default();
                let local_hash = compute_file_hash(&local_data);
                if local_hash == remote.file_hash {
                    completed += 1;
                    let _ = state_manager.set_progress("下载附件", completed, total);
                    continue;
                }
                (file_path.clone(), true)
            }
            Some((file_path, false)) => (file_path.clone(), true),
            None => (
                format!(
                    "attachments/{}/{}-{}",
                    sanitize_sync_component(&remote.item_id, "unknown-item"),
                    sanitize_sync_component(&remote.attachment_id, "attachment"),
                    sanitize_sync_component(&remote.filename, "attachment.bin")
                ),
                false,
            ),
        };

        let full_path = resolve_safe_attachment_path(&paths::quantanote_dir(), &target_path)?;
        if remote.file_size < 0 || remote.file_size as u64 > 512 * 1024 * 1024 {
            return Err(AppError::SyncError(format!(
                "附件大小无效: attachment_id={}, expected={}",
                remote.attachment_id, remote.file_size
            )));
        }
        let expected_size = remote.file_size as u64;
        let partial_path = std::path::PathBuf::from(format!("{}.qnpart", full_path.display()));
        let mut partial_data = if partial_path.exists() {
            std::fs::read(&partial_path).unwrap_or_default()
        } else {
            Vec::new()
        };

        if partial_data.len() as u64 > expected_size {
            let _ = std::fs::remove_file(&partial_path);
            partial_data.clear();
        }
        if partial_data.len() as u64 == expected_size
            && compute_file_hash(&partial_data) != remote.file_hash
        {
            let _ = std::fs::remove_file(&partial_path);
            partial_data.clear();
        }

        let mut offset = partial_data.len() as u64;
        while offset < expected_size {
            let range_end = std::cmp::min(
                offset + crate::sync::transport::ATTACHMENT_CHUNK_SIZE as u64 - 1,
                expected_size - 1,
            );
            let range = transport
                .download_attachment_range(&remote.attachment_id, offset, range_end)
                .await?;

            // 兼容旧服务端：忽略 Range 时会返回完整文件。
            if range.start == 0 {
                if range.total_size != expected_size || range.data.len() as u64 != expected_size {
                    return Err(AppError::SyncError(format!(
                        "附件大小校验失败: attachment_id={}, expected={}, actual={}",
                        remote.attachment_id,
                        expected_size,
                        range.data.len()
                    )));
                }
                partial_data = range.data;
                std::fs::write(&partial_path, &partial_data)
                    .map_err(|e| AppError::Io(format!("保存附件下载进度失败: {}", e)))?;
                break;
            }

            if range.start != offset
                || range.total_size != expected_size
                || range.data.is_empty()
                || range.data.len() as u64 > range_end - offset + 1
            {
                return Err(AppError::SyncError(format!(
                    "附件分段响应无效: attachment_id={}, offset={}",
                    remote.attachment_id, offset
                )));
            }

            use std::io::Write;
            let mut part_file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&partial_path)
                .map_err(|e| AppError::Io(format!("打开附件下载进度文件失败: {}", e)))?;
            part_file
                .write_all(&range.data)
                .map_err(|e| AppError::Io(format!("保存附件下载进度失败: {}", e)))?;
            offset += range.data.len() as u64;
            partial_data.extend_from_slice(&range.data);
        }

        let data = if partial_data.len() as u64 == expected_size {
            partial_data
        } else {
            std::fs::read(&partial_path)
                .map_err(|e| AppError::Io(format!("读取附件下载进度失败: {}", e)))?
        };
        if data.len() as u64 != expected_size {
            let _ = std::fs::remove_file(&partial_path);
            return Err(AppError::SyncError(format!(
                "附件大小校验失败: attachment_id={}, expected={}, actual={}",
                remote.attachment_id,
                expected_size,
                data.len()
            )));
        }
        let downloaded_hash = compute_file_hash(&data);
        if downloaded_hash != remote.file_hash {
            let _ = std::fs::remove_file(&partial_path);
            return Err(AppError::SyncError(format!(
                "附件下载校验失败: attachment_id={}, expected={}, actual={}",
                remote.attachment_id, remote.file_hash, downloaded_hash
            )));
        }
        attachment_repository::write_file_atomically(&full_path, &data)?;

        if !has_local_row {
            let conn = db.conn.lock().map_err(|e| {
                let _ = std::fs::remove_file(&full_path);
                AppError::Database(e.to_string())
            })?;
            let now = chrono::Utc::now().to_rfc3339();
            if let Err(error) = conn.execute(
                "INSERT OR IGNORE INTO attachments
                 (id, item_id, filename, file_path, mime_type, file_size, content_hash, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    remote.attachment_id,
                    remote.item_id,
                    remote.filename,
                    target_path,
                    remote.mime_type,
                    remote.file_size,
                    remote.file_hash,
                    now
                ],
            ) {
                let _ = std::fs::remove_file(&full_path);
                let _ = std::fs::remove_file(&partial_path);
                return Err(AppError::Database(error.to_string()));
            }
        }
        let _ = std::fs::remove_file(&partial_path);
        result.attachments_downloaded += 1;
        completed += 1;
        let _ = state_manager.set_progress("下载附件", completed, total);
    }

    Ok(())
}

pub fn collect_attachment_metas_for_commit(
    db: &DbState,
) -> Result<Vec<serde_json::Value>, AppError> {
    use crate::sync::diff::compute_file_hash;
    use crate::utils::paths;

    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let mut stmt = conn
        .prepare("SELECT id, item_id, filename, file_path, mime_type, file_size FROM attachments")
        .map_err(|e| AppError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            let file_path: String = row.get(3)?;
            let full_path = paths::quantanote_dir().join(&file_path);
            let file_hash = if full_path.exists() {
                std::fs::read(full_path)
                    .map(|data| compute_file_hash(&data))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            Ok(serde_json::json!({
                "attachment_id": row.get::<_, String>(0)?,
                "item_id": row.get::<_, String>(1)?,
                "filename": row.get::<_, String>(2)?,
                "mime_type": row.get::<_, String>(4)?,
                "file_size": row.get::<_, i64>(5)?,
                "file_hash": file_hash,
                "storage_key": "",
            }))
        })
        .map_err(|e| AppError::Database(e.to_string()))?;
    let mut result = Vec::new();
    for row in rows {
        result.push(row.map_err(|e| AppError::Database(e.to_string()))?);
    }
    Ok(result)
}

pub fn collect_local_attachments(
    db: &DbState,
) -> Result<
    Vec<(
        std::path::PathBuf,
        String,
        Vec<u8>,
        String,
        String,
        String,
        String,
    )>,
    AppError,
> {
    use crate::sync::diff::compute_file_hash;
    use crate::utils::paths;

    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;

    let mut stmt = conn
        .prepare("SELECT id, item_id, filename, file_path, mime_type FROM attachments")
        .map_err(|e| AppError::Database(e.to_string()))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| AppError::Database(e.to_string()))?;

    let mut result = Vec::new();
    for row in rows {
        let (id, item_id, filename, file_path, mime_type) =
            row.map_err(|e| AppError::Database(e.to_string()))?;
        let full_path = paths::quantanote_dir().join(&file_path);
        if full_path.exists() {
            let data = std::fs::read(&full_path).map_err(|e| AppError::Io(e.to_string()))?;
            let hash = compute_file_hash(&data);
            result.push((full_path, hash, data, id, item_id, filename, mime_type));
        }
    }

    Ok(result)
}

/// 应用拉取的远端记录；返回受影响的笔记 id（含删除标记的，用于联动向量索引清理）。
pub fn apply_pulled_records(
    records: &[SyncRecordPayload],
    db: &DbState,
) -> Result<Vec<String>, AppError> {
    use crate::repositories::attachment_repository;
    use crate::sync::{apply_attachment, apply_item, apply_item_tag, apply_tag, apply_version};

    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;

    let tx = conn
        .unchecked_transaction()
        .map_err(|e| AppError::Database(format!("开始事务失败: {}", e)))?;

    let mut sorted_records: Vec<&SyncRecordPayload> = records.iter().collect();
    sorted_records.sort_by_key(|r| table_priority(&r.table_name));
    let mut attachment_cleanup_paths = Vec::new();
    let mut affected_item_ids = Vec::new();

    for record in sorted_records {
        // 兼容旧客户端：旧版本把记录时间放在 payload 外层，没有写入标签数据本身。
        // 应用前补回元信息，避免迁移后的标签被写成默认时间。
        let mut data = record.data.clone();
        if matches!(record.table_name.as_str(), "tags" | "item_tags") {
            if let Some(object) = data.as_object_mut() {
                object
                    .entry("updated_at")
                    .or_insert_with(|| serde_json::json!(record.updated_at));
            }
        }

        if data["_deleted"].as_bool().unwrap_or(false) {
            match record.table_name.as_str() {
                "items" => {
                    let item_id = data["id"].as_str().unwrap_or_default();
                    let mut stmt = tx
                        .prepare("SELECT file_path FROM attachments WHERE item_id = ?1")
                        .map_err(|e| AppError::Database(e.to_string()))?;
                    let paths = stmt
                        .query_map(rusqlite::params![item_id], |row| row.get::<_, String>(0))
                        .map_err(|e| AppError::Database(e.to_string()))?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| AppError::Database(e.to_string()))?;
                    attachment_cleanup_paths.extend(paths);
                }
                "attachments" => {
                    let attachment_id = data["id"].as_str().unwrap_or_default();
                    if let Ok(file_path) = tx.query_row(
                        "SELECT file_path FROM attachments WHERE id = ?1",
                        rusqlite::params![attachment_id],
                        |row| row.get::<_, String>(0),
                    ) {
                        attachment_cleanup_paths.push(file_path);
                    }
                }
                _ => {}
            }
        }

        let result = match record.table_name.as_str() {
            "items" => {
                let item_id = data["id"].as_str().unwrap_or_default().to_string();
                if !item_id.is_empty() && !affected_item_ids.contains(&item_id) {
                    affected_item_ids.push(item_id);
                }
                apply_item(&tx, &data)
            }
            "tags" => apply_tag(&tx, &data),
            "item_tags" => apply_item_tag(&tx, &data),
            "versions" => apply_version(&tx, &data),
            "attachments" => apply_attachment(&tx, &data),
            _ => Ok(()),
        };
        if let Err(e) = result {
            tx.rollback()
                .map_err(|re| AppError::Database(format!("回滚事务失败: {}", re)))?;
            return Err(e);
        }
    }

    tx.commit()
        .map_err(|e| AppError::Database(format!("提交事务失败: {}", e)))?;
    drop(conn);

    attachment_repository::cleanup_file_paths_if_unreferenced(db, &attachment_cleanup_paths)?;

    Ok(affected_item_ids)
}

fn table_priority(table_name: &str) -> u8 {
    match table_name {
        "items" => 0,
        "tags" => 1,
        "item_tags" => 2,
        "versions" => 3,
        "attachments" => 4,
        _ => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sync::SyncRecordPayload;
    use crate::repositories::{attachment_repository, item_repository};

    #[test]
    fn sync_config_serialization_redacts_credentials() {
        let mut config = SyncConfig::default();
        config.server_url = "https://sync.example.test".to_string();
        config.user_id = "user-1".to_string();
        config.access_token = "access-secret".to_string();
        config.refresh_token = "refresh-secret".to_string();
        config.authenticated = true;

        let json = serde_json::to_string(&config).expect("serialize sync config");
        assert!(!json.contains("access-secret"));
        assert!(!json.contains("refresh-secret"));
        assert!(!json.contains("access_token"));
        assert!(!json.contains("refresh_token"));

        let restored: SyncConfig = serde_json::from_str(&json).expect("deserialize sync config");
        assert!(restored.access_token.is_empty());
        assert!(restored.refresh_token.is_empty());
        assert!(restored.authenticated);
    }

    #[test]
    fn persisted_sync_config_does_not_contain_credentials() {
        let db = crate::test_support::test_db();
        let mut config = SyncConfig::default();
        config.server_url = "https://sync.example.test".to_string();
        config.user_id = "user-1".to_string();
        config.access_token = "access-secret".to_string();
        config.refresh_token = "refresh-secret".to_string();

        persist_sync_config_without_tokens(&db, &config).expect("persist sync config");
        let conn = db.conn.lock().expect("lock db");
        let json: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                rusqlite::params![SYNC_CONFIG_KEY],
                |row| row.get(0),
            )
            .expect("read persisted sync config");
        assert!(!json.contains("access-secret"));
        assert!(!json.contains("refresh-secret"));
    }

    #[test]
    fn sync_queue_status_persists_retry_and_pause_state() {
        let db = crate::test_support::test_db();

        let queued = enqueue_sync(&db).expect("enqueue sync");
        assert!(queued.queued);
        assert_eq!(queued.retry_count, 0);
        assert!(queued.next_retry_at.is_none());

        let failed = record_sync_failure(&db, "network unavailable".to_string())
            .expect("record sync failure");
        assert!(failed.queued);
        assert_eq!(failed.retry_count, 1);
        assert!(failed.next_retry_at.is_some());
        assert_eq!(failed.last_error.as_deref(), Some("network unavailable"));

        let paused = set_sync_paused(&db, true).expect("pause sync");
        assert!(paused.paused);
        assert!(load_sync_queue_status(&db).paused);

        let resumed = set_sync_paused(&db, false).expect("resume sync");
        assert!(!resumed.paused);
        assert!(resumed.next_retry_at.is_none());
        assert!(resumed.last_error.is_none());

        let cleared = clear_sync_queue(&db).expect("clear sync queue");
        assert!(!cleared.queued);
        assert_eq!(cleared.retry_count, 0);
    }

    fn deleted_record(
        table_name: &str,
        record_id: &str,
        data: serde_json::Value,
    ) -> SyncRecordPayload {
        SyncRecordPayload {
            table_name: table_name.to_string(),
            record_id: record_id.to_string(),
            content_hash: String::new(),
            updated_at: "2026-08-29T00:00:00Z".to_string(),
            data,
        }
    }

    #[test]
    fn pulled_item_deletion_removes_attachment_files_after_transaction_commit() {
        let data_dir = crate::test_support::unique_temp_dir("sync-delete-item-attachments");
        let _guard = crate::test_support::lock_test_data_dir(&data_dir);
        let db = crate::test_support::test_db();
        let item = item_repository::create(
            &db,
            crate::models::item::CreateItemPayload {
                title: "同步删除笔记".to_string(),
                item_type: "note".to_string(),
                content: None,
                summary: String::new(),
            },
        )
        .expect("create item");
        let attachment = attachment_repository::add_bytes(
            &db,
            item.id.clone(),
            "image.png".to_string(),
            "image/png".to_string(),
            vec![1, 2, 3],
        )
        .expect("add attachment");

        apply_pulled_records(
            &[deleted_record(
                "items",
                &item.id,
                serde_json::json!({
                    "id": item.id,
                    "_deleted": true,
                    "deleted_at": "2026-08-29T00:00:00Z"
                }),
            )],
            &db,
        )
        .expect("apply deleted item");

        assert!(!std::path::Path::new(&attachment.file_path).exists());
        assert!(item_repository::get_item(&db, &item.id).is_err());
        let _ = std::fs::remove_dir_all(data_dir);
    }

    #[test]
    fn pulled_attachment_deletion_removes_attachment_file_after_transaction_commit() {
        let data_dir = crate::test_support::unique_temp_dir("sync-delete-attachment");
        let _guard = crate::test_support::lock_test_data_dir(&data_dir);
        let db = crate::test_support::test_db();
        let item = item_repository::create(
            &db,
            crate::models::item::CreateItemPayload {
                title: "同步删除附件".to_string(),
                item_type: "note".to_string(),
                content: None,
                summary: String::new(),
            },
        )
        .expect("create item");
        let attachment = attachment_repository::add_bytes(
            &db,
            item.id.clone(),
            "image.png".to_string(),
            "image/png".to_string(),
            vec![4, 5, 6],
        )
        .expect("add attachment");

        apply_pulled_records(
            &[deleted_record(
                "attachments",
                &attachment.id,
                serde_json::json!({
                    "id": attachment.id,
                    "_deleted": true,
                    "deleted_at": "2026-08-29T00:00:00Z"
                }),
            )],
            &db,
        )
        .expect("apply deleted attachment");

        assert!(!std::path::Path::new(&attachment.file_path).exists());
        assert!(attachment_repository::get_by_item(&db, &item.id)
            .expect("list attachments")
            .is_empty());
        let _ = std::fs::remove_dir_all(data_dir);
    }
}
