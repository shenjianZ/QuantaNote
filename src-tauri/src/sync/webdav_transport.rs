//! WebDAV 真同步传输层。
//!
//! 服务端是哑存储（坚果云/NextCloud 等通用 WebDAV），同步引擎所需的
//! "快照元信息 + 全量记录 + 附件 blob" 全部落在 WebDAV 文件布局上：
//!
//! ```text
//! <root>/meta.json                        # { latest_snapshot_id, version, snapshots[] }
//! <root>/snapshots/<snapshot_id>.json.gz  # 全量记录 + 附件清单（gzip JSON）
//! <root>/attachments/<attachment_id>      # 附件原文件
//! ```
//!
//! 并发控制：commit 前重新读取 meta.json，PUT 回写时带 If-Match ETag（服务器支持时），
//! 冲突（412）返回错误由上层重试完整同步；快照保留最近 MAX_SNAPSHOTS_KEPT 份作为恢复点。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::models::sync::{PushedRecord, SyncRecordPayload};
use crate::sync::transport::{
    AttachmentDiffResult, CommitResult, PullResult, PushResult, RecordMetaInfo,
    RemoteAttachmentInfo, SnapshotInfo, SyncTransportApi,
};

pub const MAX_SNAPSHOTS_KEPT: usize = 5;
pub const DEFAULT_REMOTE_DIR: &str = "quantanote-sync";

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct WebdavMeta {
    #[serde(default)]
    pub latest_snapshot_id: String,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub snapshots: Vec<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct WebdavSnapshot {
    snapshot_id: String,
    created_at: String,
    records: Vec<SyncRecordPayload>,
    #[serde(default)]
    attachments: Vec<RemoteAttachmentInfo>,
}

#[derive(Debug, Clone)]
pub struct WebDavGet {
    pub bytes: Vec<u8>,
    pub etag: Option<String>,
}

/// WebDAV 存储原语（GET/PUT/DELETE/MKCOL）。生产走 HTTP，测试用内存实现。
pub trait WebDavStore: Send + Sync {
    /// 404 返回 Ok(None)。
    async fn get(&self, path: &str) -> Result<Option<WebDavGet>, AppError>;
    /// Range GET（服务器忽略 Range 时返回 start=0 的全量数据）。
    async fn get_range(
        &self,
        path: &str,
        start: u64,
        end: u64,
    ) -> Result<Option<crate::sync::transport::AttachmentDownloadRange>, AppError>;
    /// `if_match_etag` 存在且与服务器当前 ETag 不一致时返回 CAS 冲突错误。
    async fn put(
        &self,
        path: &str,
        bytes: Vec<u8>,
        if_match_etag: Option<&str>,
    ) -> Result<(), AppError>;
    async fn delete(&self, path: &str) -> Result<(), AppError>;
    /// 返回是否成功创建（已存在也算成功）。
    async fn mkcol(&self, path: &str) -> Result<bool, AppError>;
}

fn normalize_remote_dir(dir: &str) -> String {
    let trimmed = dir.trim().trim_matches('/');
    if trimmed.is_empty() {
        DEFAULT_REMOTE_DIR.to_string()
    } else {
        trimmed.to_string()
    }
}

fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>, AppError> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| AppError::Io(e.to_string()))?;
    encoder.finish().map_err(|e| AppError::Io(e.to_string()))
}

fn gunzip_bytes(data: &[u8]) -> Result<Vec<u8>, AppError> {
    use std::io::Read;
    let mut decoder = flate2::read::GzDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| AppError::Io(e.to_string()))?;
    Ok(out)
}

pub struct WebDavSyncTransport<S: WebDavStore> {
    store: S,
    remote_dir: String,
    /// push_records 缓冲，commit 时组装进新快照后清空。
    pending_push: tokio::sync::Mutex<Vec<SyncRecordPayload>>,
}

/// meta CAS（If-Match）冲突错误文案：commit 重试逻辑据此识别 412。
pub(crate) const CAS_CONFLICT_MSG: &str = "远端已被其他设备更新，请重新同步";

fn is_cas_conflict(error: &AppError) -> bool {
    matches!(error, AppError::SyncError(message) if message == CAS_CONFLICT_MSG)
}

/// 记录集是否与远端快照完全一致（排序后按序列化字节比较）。
fn records_unchanged(
    new: &HashMap<(String, String), SyncRecordPayload>,
    remote: &[SyncRecordPayload],
) -> bool {
    if new.len() != remote.len() {
        return false;
    }
    let mut new_sorted: Vec<&SyncRecordPayload> = new.values().collect();
    new_sorted.sort_by(|a, b| (&a.table_name, &a.record_id).cmp(&(&b.table_name, &b.record_id)));
    let mut remote_sorted: Vec<&SyncRecordPayload> = remote.iter().collect();
    remote_sorted.sort_by(|a, b| (&a.table_name, &a.record_id).cmp(&(&b.table_name, &b.record_id)));
    serde_json::to_string(&new_sorted).ok() == serde_json::to_string(&remote_sorted).ok()
}

/// 附件清单是否与远端快照完全一致。
fn attachments_unchanged(new: &[RemoteAttachmentInfo], remote: &[RemoteAttachmentInfo]) -> bool {
    if new.len() != remote.len() {
        return false;
    }
    let serialize = |list: &[RemoteAttachmentInfo]| -> Vec<String> {
        list.iter()
            .filter_map(|value| serde_json::to_string(value).ok())
            .collect()
    };
    let mut a = serialize(new);
    let mut b = serialize(remote);
    a.sort();
    b.sort();
    a == b
}

impl<S: WebDavStore> WebDavSyncTransport<S> {
    pub fn new(store: S, remote_dir: &str) -> Self {
        Self {
            store,
            remote_dir: normalize_remote_dir(remote_dir),
            pending_push: tokio::sync::Mutex::new(Vec::new()),
        }
    }

    fn meta_path(&self) -> String {
        format!("{}/meta.json", self.remote_dir)
    }

    fn snapshot_path(&self, snapshot_id: &str) -> String {
        format!("{}/snapshots/{}.json.gz", self.remote_dir, snapshot_id)
    }

    fn attachment_path(&self, attachment_id: &str) -> String {
        format!("{}/attachments/{}", self.remote_dir, attachment_id)
    }

    /// 确保 root 与子目录存在（幂等，失败忽略——多数服务器 PUT 时自动建路径或返回 409 再处理）。
    pub async fn ensure_layout(&self) {
        let _ = self.store.mkcol(&self.remote_dir).await;
        let _ = self
            .store
            .mkcol(&format!("{}/snapshots", self.remote_dir))
            .await;
        let _ = self
            .store
            .mkcol(&format!("{}/attachments", self.remote_dir))
            .await;
    }

    async fn read_meta(&self) -> Result<(WebdavMeta, Option<String>), AppError> {
        match self.store.get(&self.meta_path()).await? {
            None => Ok((WebdavMeta::default(), None)),
            Some(found) => {
                let etag = found.etag.clone();
                let meta: WebdavMeta = serde_json::from_slice(&found.bytes)
                    .map_err(|e| AppError::SyncError(format!("meta.json 解析失败: {}", e)))?;
                Ok((meta, etag))
            }
        }
    }

    async fn read_snapshot(&self, snapshot_id: &str) -> Result<Option<WebdavSnapshot>, AppError> {
        match self.store.get(&self.snapshot_path(snapshot_id)).await? {
            None => Ok(None),
            Some(found) => {
                let raw = gunzip_bytes(&found.bytes)?;
                let snapshot: WebdavSnapshot = serde_json::from_slice(&raw)
                    .map_err(|e| AppError::SyncError(format!("快照文件解析失败: {}", e)))?;
                Ok(Some(snapshot))
            }
        }
    }

    /// 单次 commit 尝试：组装快照（远端最新 ∪ 本次推送）→ 上传 → CAS 回写 meta。
    async fn commit_attempt(
        &self,
        pending_records: &[SyncRecordPayload],
        attachments: &[serde_json::Value],
    ) -> Result<CommitResult, AppError> {
        let (meta, meta_etag) = self.read_meta().await?;

        // 删除传播：本次推送中的附件 tombstone → 删除远端 blob 文件（尽力而为）
        for record in pending_records {
            if record.table_name == "attachments"
                && record.data.get("_deleted") == Some(&serde_json::json!(true))
            {
                let _ = self
                    .store
                    .delete(&self.attachment_path(&record.record_id))
                    .await;
            }
        }

        // 新快照记录集 = 最新远端快照 ∪ 本次推送（推送覆盖同键记录，tombstone 也以记录形态覆盖）
        let mut records_map: HashMap<(String, String), SyncRecordPayload> = HashMap::new();
        let mut remote_snapshot: Option<WebdavSnapshot> = None;
        if !meta.latest_snapshot_id.is_empty() {
            if let Some(snapshot) = self.read_snapshot(&meta.latest_snapshot_id).await? {
                for record in snapshot.records.iter() {
                    records_map.insert(
                        (record.table_name.clone(), record.record_id.clone()),
                        record.clone(),
                    );
                }
                remote_snapshot = Some(snapshot);
            }
        }
        for record in pending_records {
            records_map.insert(
                (record.table_name.clone(), record.record_id.clone()),
                record.clone(),
            );
        }

        let attachment_list: Vec<RemoteAttachmentInfo> = attachments
            .iter()
            .filter_map(|value| serde_json::from_value(value.clone()).ok())
            .collect();

        // 无新推送且记录/附件与远端一致：跳过快照上传与 meta 回写，避免空转全量重传
        if pending_records.is_empty() {
            if let Some(remote) = remote_snapshot.as_ref() {
                if records_unchanged(&records_map, &remote.records)
                    && attachments_unchanged(&attachment_list, &remote.attachments)
                {
                    return Ok(CommitResult {
                        snapshot_id: meta.latest_snapshot_id.clone(),
                        created_at: meta.updated_at.clone(),
                    });
                }
            }
        }

        let now = chrono::Utc::now().to_rfc3339();
        let new_id = format!(
            "snap-{}-{}",
            chrono::Utc::now().format("%Y%m%d%H%M%S%3f"),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let snapshot = WebdavSnapshot {
            snapshot_id: new_id.clone(),
            created_at: now.clone(),
            records: records_map.into_values().collect(),
            attachments: attachment_list,
        };
        let json = serde_json::to_vec(&snapshot)
            .map_err(|e| AppError::SyncError(format!("快照序列化失败: {}", e)))?;
        let compressed = gzip_bytes(&json)?;
        self.store
            .put(&self.snapshot_path(&new_id), compressed, None)
            .await?;

        // CAS 回写 meta：ETag 不匹配说明另一设备刚 commit 过
        let mut next_meta = meta;
        next_meta.snapshots.insert(0, new_id.clone());
        let keep: Vec<String> = next_meta
            .snapshots
            .iter()
            .take(MAX_SNAPSHOTS_KEPT)
            .cloned()
            .collect();
        let removed: Vec<String> = next_meta
            .snapshots
            .iter()
            .skip(MAX_SNAPSHOTS_KEPT)
            .cloned()
            .collect();
        next_meta.snapshots = keep;
        next_meta.latest_snapshot_id = new_id.clone();
        next_meta.version = next_meta.version.saturating_add(1);
        next_meta.updated_at = now.clone();
        let meta_json = serde_json::to_vec(&next_meta)
            .map_err(|e| AppError::SyncError(format!("meta 序列化失败: {}", e)))?;
        self.store
            .put(&self.meta_path(), meta_json, meta_etag.as_deref())
            .await?;

        // 清理超出保留数的旧快照（尽力而为）
        for snapshot_id in removed {
            let _ = self.store.delete(&self.snapshot_path(&snapshot_id)).await;
        }

        Ok(CommitResult {
            snapshot_id: new_id,
            created_at: now,
        })
    }
}

impl<S: WebDavStore> SyncTransportApi for WebDavSyncTransport<S> {
    async fn test_connection(&self) -> Result<bool, AppError> {
        // 真实探测：逐级 MKCOL（已存在/服务器自管路径返回 405 也视为成功），
        // 认证失败、地址不可达、无写权限等错误原样透传，避免"假成功"误导用户。
        self.store.mkcol(&self.remote_dir).await?;
        self.store
            .mkcol(&format!("{}/snapshots", self.remote_dir))
            .await?;
        self.store
            .mkcol(&format!("{}/attachments", self.remote_dir))
            .await?;
        Ok(true)
    }

    async fn get_latest_snapshot(&self) -> Result<Option<SnapshotInfo>, AppError> {
        let (meta, _) = self.read_meta().await?;
        if meta.latest_snapshot_id.is_empty() {
            return Ok(None);
        }
        Ok(Some(SnapshotInfo {
            snapshot_id: meta.latest_snapshot_id.clone(),
            data_hash: String::new(),
            record_count: meta.snapshots.len().min(i32::MAX as usize) as i32,
            total_size: 0,
            created_at: meta.updated_at.clone(),
        }))
    }

    async fn get_snapshot_records(
        &self,
        snapshot_id: &str,
    ) -> Result<Vec<RecordMetaInfo>, AppError> {
        match self.read_snapshot(snapshot_id).await? {
            None => Ok(Vec::new()),
            Some(snapshot) => Ok(snapshot
                .records
                .into_iter()
                .map(|r| RecordMetaInfo {
                    table_name: r.table_name,
                    record_id: r.record_id,
                    content_hash: r.content_hash,
                    updated_at: r.updated_at,
                })
                .collect()),
        }
    }

    async fn push_records(&self, records: Vec<SyncRecordPayload>) -> Result<PushResult, AppError> {
        let accepted = records.iter().map(|r| r.record_id.clone()).collect();
        self.pending_push.lock().await.extend(records);
        Ok(PushResult {
            accepted,
            skipped: Vec::new(),
        })
    }

    async fn pull_records(&self, _since_snapshot_id: Option<&str>) -> Result<PullResult, AppError> {
        // 哑存储无增量语义：始终返回最新快照全量，由客户端 diff/apply 层消化。
        let (meta, _) = self.read_meta().await?;
        if meta.latest_snapshot_id.is_empty() {
            return Ok(PullResult {
                records: Vec::new(),
                snapshot_id: String::new(),
            });
        }
        let snapshot = self
            .read_snapshot(&meta.latest_snapshot_id)
            .await?
            .unwrap_or_else(|| WebdavSnapshot {
                snapshot_id: meta.latest_snapshot_id.clone(),
                created_at: String::new(),
                records: Vec::new(),
                attachments: Vec::new(),
            });
        Ok(PullResult {
            records: snapshot.records,
            snapshot_id: snapshot.snapshot_id,
        })
    }

    async fn diff_attachments(
        &self,
        hashes: Vec<String>,
    ) -> Result<AttachmentDiffResult, AppError> {
        let (meta, _) = self.read_meta().await?;
        let remote: Vec<RemoteAttachmentInfo> = if meta.latest_snapshot_id.is_empty() {
            Vec::new()
        } else {
            self.read_snapshot(&meta.latest_snapshot_id)
                .await?
                .map(|s| s.attachments)
                .unwrap_or_default()
        };
        let remote_hashes: HashSet<String> = remote.iter().map(|a| a.file_hash.clone()).collect();
        let missing = hashes
            .into_iter()
            .filter(|h| !h.is_empty() && !remote_hashes.contains(h))
            .collect();
        Ok(AttachmentDiffResult {
            missing,
            remote_attachments: remote,
        })
    }

    async fn upload_attachment_resumable(
        &self,
        attachment_id: &str,
        _item_id: &str,
        _filename: &str,
        _mime_type: &str,
        _file_hash: &str,
        _snapshot_id: &str,
        data: Vec<u8>,
    ) -> Result<String, AppError> {
        // WebDAV 无分片原语，整文件上传（附件已有 50MB 上限）。
        self.ensure_layout().await;
        self.store
            .put(&self.attachment_path(attachment_id), data, None)
            .await?;
        Ok(attachment_id.to_string())
    }

    async fn download_attachment(&self, attachment_id: &str) -> Result<Vec<u8>, AppError> {
        match self.store.get(&self.attachment_path(attachment_id)).await? {
            Some(found) => Ok(found.bytes),
            None => Err(AppError::SyncError(format!(
                "远端附件不存在: {}",
                attachment_id
            ))),
        }
    }

    async fn download_attachment_range(
        &self,
        attachment_id: &str,
        start: u64,
        end: u64,
    ) -> Result<crate::sync::transport::AttachmentDownloadRange, AppError> {
        match self
            .store
            .get_range(&self.attachment_path(attachment_id), start, end)
            .await?
        {
            Some(range) => Ok(range),
            None => Err(AppError::SyncError(format!(
                "远端附件不存在: {}",
                attachment_id
            ))),
        }
    }

    async fn commit_sync(
        &self,
        _pushed_records: Vec<PushedRecord>,
        attachments: Vec<serde_json::Value>,
        _attachments_complete: bool,
    ) -> Result<CommitResult, AppError> {
        self.ensure_layout().await;
        let pending_records: Vec<SyncRecordPayload> = {
            let mut pending = self.pending_push.lock().await;
            std::mem::take(&mut *pending)
        };
        // meta CAS 冲突（另一设备刚 commit）时重拉远端状态重试一次，避免瞬态冲突进退避队列
        let result = match self.commit_attempt(&pending_records, &attachments).await {
            Err(error) if is_cas_conflict(&error) => {
                log::info!("WebDAV meta CAS 冲突，重试 commit");
                self.commit_attempt(&pending_records, &attachments).await
            }
            other => other,
        };
        if result.is_err() {
            // 提交失败：记录放回缓冲，下次同步重试
            self.pending_push.lock().await.extend(pending_records);
        }
        result
    }

    async fn get_tokens(&self) -> (String, String) {
        (String::new(), String::new())
    }
}

/// 生产 HTTP WebDAV 存储（Basic Auth）。
pub struct HttpWebDavStore {
    client: reqwest::Client,
    base_url: String,
    username: String,
    password: String,
}

impl HttpWebDavStore {
    /// accept_invalid_certs：自签证书场景跳过 TLS 校验（私有网络自担风险），默认 false。
    pub fn new(base_url: &str, username: &str, password: &str, accept_invalid_certs: bool) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(120))
                .danger_accept_invalid_certs(accept_invalid_certs)
                .build()
                .unwrap_or_default(),
            base_url: base_url.trim_end_matches('/').to_string(),
            username: username.to_string(),
            password: password.to_string(),
        }
    }

    fn url(&self, path: &str) -> Result<reqwest::Url, AppError> {
        reqwest::Url::parse(&format!("{}/{}", self.base_url, path))
            .map_err(|e| AppError::Validation(format!("WebDAV 地址无效: {}", e)))
    }

    async fn put_once(
        &self,
        path: &str,
        bytes: &[u8],
        if_match_etag: Option<&str>,
    ) -> Result<(), AppError> {
        let mut request = self
            .client
            .put(self.url(path)?)
            .basic_auth(&self.username, Some(&self.password))
            .body(bytes.to_vec());
        if let Some(etag) = if_match_etag {
            request = request.header(reqwest::header::IF_MATCH, etag);
        }
        let resp = request
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("WebDAV 请求失败: {}", e)))?;
        match resp.status().as_u16() {
            200 | 201 | 204 => Ok(()),
            409 => Err(AppError::SyncError("WebDAV PUT 409".to_string())),
            412 => Err(AppError::SyncError(CAS_CONFLICT_MSG.to_string())),
            401 | 403 => Err(AppError::SyncError(
                "WebDAV 认证失败，请检查用户名与应用密码".to_string(),
            )),
            status => Err(AppError::SyncError(format!(
                "WebDAV PUT 失败: HTTP {}",
                status
            ))),
        }
    }
}

impl WebDavStore for HttpWebDavStore {
    async fn get(&self, path: &str) -> Result<Option<WebDavGet>, AppError> {
        let resp = self
            .client
            .get(self.url(path)?)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("WebDAV 请求失败: {}", e)))?;
        match resp.status().as_u16() {
            200 | 203 => {
                let etag = resp
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| AppError::SyncError(format!("WebDAV 读取失败: {}", e)))?;
                Ok(Some(WebDavGet {
                    bytes: bytes.to_vec(),
                    etag,
                }))
            }
            404 => Ok(None),
            401 | 403 => Err(AppError::SyncError(
                "WebDAV 认证失败，请检查用户名与应用密码".to_string(),
            )),
            status => Err(AppError::SyncError(format!(
                "WebDAV GET 失败: HTTP {}",
                status
            ))),
        }
    }

    async fn get_range(
        &self,
        path: &str,
        start: u64,
        end: u64,
    ) -> Result<Option<crate::sync::transport::AttachmentDownloadRange>, AppError> {
        let resp = self
            .client
            .get(self.url(path)?)
            .basic_auth(&self.username, Some(&self.password))
            .header(reqwest::header::RANGE, format!("bytes={}-{}", start, end))
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("WebDAV 请求失败: {}", e)))?;
        match resp.status().as_u16() {
            206 => {
                let content_range = resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
                    .ok_or_else(|| AppError::SyncError("缺少 Content-Range".to_string()))?;
                let (_, range) = content_range
                    .split_once(' ')
                    .ok_or_else(|| AppError::SyncError("Content-Range 格式无效".to_string()))?;
                let (range, total) = range
                    .split_once('/')
                    .ok_or_else(|| AppError::SyncError("Content-Range 格式无效".to_string()))?;
                let (range_start, _) = range
                    .split_once('-')
                    .ok_or_else(|| AppError::SyncError("Content-Range 格式无效".to_string()))?;
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| AppError::SyncError(format!("WebDAV 读取失败: {}", e)))?;
                Ok(Some(crate::sync::transport::AttachmentDownloadRange {
                    data: bytes.to_vec(),
                    start: range_start
                        .parse()
                        .map_err(|_| AppError::SyncError("Content-Range 起点无效".to_string()))?,
                    total_size: total
                        .parse()
                        .map_err(|_| AppError::SyncError("Content-Range 总大小无效".to_string()))?,
                }))
            }
            200 => {
                // 服务器忽略 Range，返回全量
                let bytes = resp
                    .bytes()
                    .await
                    .map_err(|e| AppError::SyncError(format!("WebDAV 读取失败: {}", e)))?;
                Ok(Some(crate::sync::transport::AttachmentDownloadRange {
                    data: bytes.to_vec(),
                    start: 0,
                    total_size: bytes.len() as u64,
                }))
            }
            404 => Ok(None),
            401 | 403 => Err(AppError::SyncError(
                "WebDAV 认证失败，请检查用户名与应用密码".to_string(),
            )),
            status => Err(AppError::SyncError(format!(
                "WebDAV GET 失败: HTTP {}",
                status
            ))),
        }
    }

    async fn put(
        &self,
        path: &str,
        bytes: Vec<u8>,
        if_match_etag: Option<&str>,
    ) -> Result<(), AppError> {
        match self.put_once(path, &bytes, if_match_etag).await {
            Err(AppError::SyncError(message)) if message.contains("409") => {
                // 父目录不存在：创建后带原内容重试一次
                if let Some((parent, _)) = path.rsplit_once('/') {
                    let _ = self.mkcol(parent).await;
                }
                self.put_once(path, &bytes, if_match_etag).await
            }
            other => other,
        }
    }

    async fn delete(&self, path: &str) -> Result<(), AppError> {
        let resp = self
            .client
            .delete(self.url(path)?)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("WebDAV 请求失败: {}", e)))?;
        match resp.status().as_u16() {
            200 | 202 | 204 | 404 => Ok(()),
            401 | 403 => Err(AppError::SyncError(
                "WebDAV 认证失败，请检查用户名与应用密码".to_string(),
            )),
            status => Err(AppError::SyncError(format!(
                "WebDAV DELETE 失败: HTTP {}",
                status
            ))),
        }
    }

    async fn mkcol(&self, path: &str) -> Result<bool, AppError> {
        let method = reqwest::Method::from_bytes(b"MKCOL")
            .map_err(|e| AppError::SyncError(format!("无效方法: {}", e)))?;
        let resp = self
            .client
            .request(method, self.url(path)?)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .await
            .map_err(|e| AppError::SyncError(format!("WebDAV 请求失败: {}", e)))?;
        match resp.status().as_u16() {
            200 | 201 | 405 => Ok(true),
            401 | 403 => Err(AppError::SyncError(
                "WebDAV 认证失败，请检查用户名与应用密码".to_string(),
            )),
            status => Err(AppError::SyncError(format!(
                "WebDAV MKCOL 失败: HTTP {}",
                status
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Default)]
    struct MemoryStore {
        files: std::sync::Mutex<HashMap<String, (Vec<u8>, u64)>>,
        /// 测试钩子：下一次带 If-Match 的 put 强制返回 CAS 冲突（模拟另一设备抢先 commit）。
        fail_next_cas: std::sync::atomic::AtomicBool,
    }

    fn mem_etag(version: u64) -> String {
        format!("\"mem-{}\"", version)
    }

    impl WebDavStore for MemoryStore {
        async fn get(&self, path: &str) -> Result<Option<WebDavGet>, AppError> {
            let files = self.files.lock().unwrap();
            match files.get(path) {
                Some((bytes, version)) => Ok(Some(WebDavGet {
                    bytes: bytes.clone(),
                    etag: Some(mem_etag(*version)),
                })),
                None => Ok(None),
            }
        }

        async fn get_range(
            &self,
            path: &str,
            start: u64,
            end: u64,
        ) -> Result<Option<crate::sync::transport::AttachmentDownloadRange>, AppError> {
            let files = self.files.lock().unwrap();
            match files.get(path) {
                Some((bytes, _)) => {
                    let total = bytes.len() as u64;
                    if start >= total {
                        return Ok(Some(crate::sync::transport::AttachmentDownloadRange {
                            data: Vec::new(),
                            start,
                            total_size: total,
                        }));
                    }
                    let slice_end = (end + 1).min(total) as usize;
                    Ok(Some(crate::sync::transport::AttachmentDownloadRange {
                        data: bytes[start as usize..slice_end].to_vec(),
                        start,
                        total_size: total,
                    }))
                }
                None => Ok(None),
            }
        }

        async fn put(
            &self,
            path: &str,
            bytes: Vec<u8>,
            if_match_etag: Option<&str>,
        ) -> Result<(), AppError> {
            let mut files = self.files.lock().unwrap();
            if let Some(etag) = if_match_etag {
                if self
                    .fail_next_cas
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
                {
                    return Err(AppError::SyncError(CAS_CONFLICT_MSG.to_string()));
                }
                let current = files.get(path).map(|(_, v)| mem_etag(*v));
                if current.as_deref() != Some(etag) {
                    return Err(AppError::SyncError(CAS_CONFLICT_MSG.to_string()));
                }
            }
            let next = files.get(path).map(|(_, v)| v + 1).unwrap_or(1);
            files.insert(path.to_string(), (bytes, next));
            Ok(())
        }

        async fn delete(&self, path: &str) -> Result<(), AppError> {
            self.files.lock().unwrap().remove(path);
            Ok(())
        }

        async fn mkcol(&self, _path: &str) -> Result<bool, AppError> {
            Ok(true)
        }
    }

    fn record(table: &str, id: &str, deleted: bool) -> SyncRecordPayload {
        let mut data = json!({ "id": id, "title": format!("笔记 {}", id) });
        if deleted {
            data["_deleted"] = json!(true);
        }
        SyncRecordPayload {
            table_name: table.to_string(),
            record_id: id.to_string(),
            content_hash: format!("hash-{}", id),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
            data,
        }
    }

    async fn commit(transport: &WebDavSyncTransport<MemoryStore>, count: usize) -> CommitResult {
        transport
            .commit_sync(
                vec![],
                vec![json!({
                    "attachment_id": format!("att-{}", count),
                    "file_hash": format!("hash-att-{}", count),
                    "item_id": "item-1",
                    "filename": "图.png",
                    "mime_type": "image/png",
                    "file_size": 8,
                })],
                true,
            )
            .await
            .expect("commit")
    }

    #[tokio::test]
    async fn first_commit_creates_snapshot_and_meta() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "/quantanote/");
        assert!(transport.get_latest_snapshot().await.unwrap().is_none());

        transport
            .push_records(vec![
                record("items", "item-1", false),
                record("items", "item-2", false),
            ])
            .await
            .unwrap();
        let commit = commit(&transport, 1).await;
        assert!(commit.snapshot_id.starts_with("snap-"));

        let latest = transport
            .get_latest_snapshot()
            .await
            .unwrap()
            .expect("snapshot");
        assert_eq!(latest.snapshot_id, commit.snapshot_id);

        let pulled = transport.pull_records(None).await.unwrap();
        assert_eq!(pulled.records.len(), 2);
        assert_eq!(pulled.snapshot_id, commit.snapshot_id);

        let metas = transport
            .get_snapshot_records(&commit.snapshot_id)
            .await
            .unwrap();
        assert_eq!(metas.len(), 2);
    }

    #[tokio::test]
    async fn second_commit_merges_and_keeps_five_snapshots() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "quantanote");

        transport
            .push_records(vec![record("items", "item-1", false)])
            .await
            .unwrap();
        commit(&transport, 1).await;

        // 更新 item-1 + 新增 item-2 + tombstone 一条 tag
        transport
            .push_records(vec![
                record("items", "item-1", false),
                record("items", "item-2", false),
                record("tags", "tag-old", true),
            ])
            .await
            .unwrap();
        commit(&transport, 2).await;

        let pulled = transport.pull_records(None).await.unwrap();
        assert_eq!(pulled.records.len(), 3);
        assert!(pulled
            .records
            .iter()
            .any(|r| r.record_id == "tag-old" && r.data.get("_deleted") == Some(&json!(true))));

        for index in 3..=7 {
            transport
                .push_records(vec![record("items", &format!("item-{}", index), false)])
                .await
                .unwrap();
            commit(&transport, index).await;
        }

        let (meta, _) = transport.read_meta().await.unwrap();
        assert_eq!(meta.snapshots.len(), MAX_SNAPSHOTS_KEPT);
        assert_eq!(meta.latest_snapshot_id, meta.snapshots[0]);
        assert_eq!(meta.version, 7);
    }

    #[tokio::test]
    async fn diff_attachments_reports_missing_and_remote() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "qn");

        // 无快照时全部 missing
        let diff = transport
            .diff_attachments(vec!["h1".to_string(), "h2".to_string()])
            .await
            .unwrap();
        assert_eq!(diff.missing.len(), 2);
        assert!(diff.remote_attachments.is_empty());

        transport
            .push_records(vec![record("items", "item-1", false)])
            .await
            .unwrap();
        commit(&transport, 1).await; // 提交包含 att-1/hash-att-1

        let diff = transport
            .diff_attachments(vec!["hash-att-1".to_string(), "h2".to_string()])
            .await
            .unwrap();
        assert_eq!(diff.missing, vec!["h2".to_string()]);
        assert_eq!(diff.remote_attachments.len(), 1);
        assert_eq!(diff.remote_attachments[0].attachment_id, "att-1");
    }

    #[tokio::test]
    async fn attachment_upload_download_roundtrip() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "qn");
        transport
            .upload_attachment_resumable(
                "att-1",
                "item-1",
                "图.png",
                "image/png",
                "h1",
                "pending",
                vec![1, 2, 3],
            )
            .await
            .unwrap();
        let bytes = transport.download_attachment("att-1").await.unwrap();
        assert_eq!(bytes, vec![1, 2, 3]);
    }

    #[tokio::test]
    async fn commit_without_changes_skips_reupload() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "qn");
        transport
            .push_records(vec![record("items", "item-1", false)])
            .await
            .unwrap();
        let first = commit(&transport, 1).await;

        let (meta_before, _) = transport.read_meta().await.unwrap();
        let snapshot_files_before = {
            let store_files = transport.store.files.lock().unwrap();
            store_files
                .keys()
                .filter(|k| k.contains("snapshots/"))
                .count()
        };

        // 无新推送、附件清单一致：再次 commit 应跳过快照上传与 meta 回写
        let second = commit(&transport, 1).await;
        assert_eq!(second.snapshot_id, first.snapshot_id);

        let (meta_after, _) = transport.read_meta().await.unwrap();
        assert_eq!(meta_after.version, meta_before.version, "meta 版本不应前进");
        let snapshot_files_after = {
            let store_files = transport.store.files.lock().unwrap();
            store_files
                .keys()
                .filter(|k| k.contains("snapshots/"))
                .count()
        };
        assert_eq!(
            snapshot_files_after, snapshot_files_before,
            "不应新增快照文件"
        );
    }

    #[tokio::test]
    async fn commit_retries_once_on_cas_conflict() {
        let store = MemoryStore::default();
        // 首次 commit 建好 meta 后，让下一次 meta 回写模拟 412 冲突
        let transport = WebDavSyncTransport::new(store, "qn");
        transport
            .push_records(vec![record("items", "item-1", false)])
            .await
            .unwrap();
        commit(&transport, 1).await;

        transport
            .push_records(vec![record("items", "item-2", false)])
            .await
            .unwrap();
        transport
            .store
            .fail_next_cas
            .store(true, std::sync::atomic::Ordering::SeqCst);

        // CAS 冲突应自动重试一次并最终成功，而不是报错进退避队列
        let result = commit(&transport, 2).await;
        let (meta, _) = transport.read_meta().await.unwrap();
        assert_eq!(meta.version, 2);
        let pulled = transport.pull_records(None).await.unwrap();
        assert!(pulled.records.iter().any(|r| r.record_id == "item-2"));
        assert_eq!(pulled.snapshot_id, result.snapshot_id);
    }

    #[tokio::test]
    async fn concurrent_meta_update_conflicts_on_etag() {
        let store = MemoryStore::default();
        store
            .put("qn/meta.json", b"{}".to_vec(), None)
            .await
            .unwrap();
        let stale = store.get("qn/meta.json").await.unwrap().unwrap().etag;

        // 模拟另一设备先行写入，meta 版本前进
        store
            .put("qn/meta.json", b"{\"version\":9}".to_vec(), None)
            .await
            .unwrap();

        let err = store
            .put("qn/meta.json", b"{}".to_vec(), stale.as_deref())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("其他设备"));
    }

    #[tokio::test]
    async fn pull_on_empty_store_returns_empty() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "qn");
        let pulled = transport.pull_records(None).await.unwrap();
        assert!(pulled.records.is_empty());
        assert!(pulled.snapshot_id.is_empty());
    }

    #[test]
    fn remote_dir_normalization() {
        let transport = WebDavSyncTransport::new(MemoryStore::default(), "/a/b//");
        assert_eq!(transport.meta_path(), "a/b/meta.json");
        let default_dir = WebDavSyncTransport::new(MemoryStore::default(), "  ");
        assert_eq!(default_dir.meta_path(), "quantanote-sync/meta.json");
    }

    // 引用以满足未使用的 PushedRecord 导入检查（commit_sync 参数在 WebDAV 实现中被忽略）
    #[allow(dead_code)]
    fn _pushed_record_marker() -> Option<PushedRecord> {
        None
    }
}
