//! 本地 embedding 推理与笔记向量索引（全库问答 RAG 的向量路）。
//!
//! 模型：BAAI/bge-small-zh-v1.5（BERT 架构，512 token，512 维，~90MB safetensors），
//! candle 纯 Rust CPU 推理，全平台（含 Android）无需外部二进制。
//! 模型文件首用时从 HuggingFace 下载到 ~/.quantanote/models/（支持镜像源），
//! 推理全本地，笔记内容不外发。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;

use serde::Serialize;
use tokenizers::Tokenizer;

use crate::db::DbState;
use crate::error::AppError;
use crate::utils::ids::new_id;
use crate::utils::paths;

pub const MODEL_ID: &str = "bge-small-zh-v1.5";
pub const EMBEDDING_DIM: usize = 512;
const MAX_CHUNK_CHARS: usize = 500;
const MAX_CHUNKS_PER_ITEM: usize = 16;
const HF_BASE: &str = "https://huggingface.co/BAAI/bge-small-zh-v1.5/resolve/main";
const HF_MIRROR_FALLBACK: &str = "https://hf-mirror.com/BAAI/bge-small-zh-v1.5/resolve/main";
const MODEL_FILES: [&str; 3] = ["model.safetensors", "tokenizer.json", "config.json"];
/// 单文件单源尝试次数（配合 .part 断点续传，重试成本低）
const DOWNLOAD_ATTEMPTS_PER_SOURCE: usize = 2;
/// 源间切换间隔（毫秒）
const DOWNLOAD_SOURCE_RETRY_DELAY_MS: u64 = 800;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingStatus {
    pub model_downloaded: bool,
    pub runtime_ready: bool,
    pub indexing: bool,
    pub indexed_items: i64,
    pub chunk_count: i64,
    pub model_id: String,
    pub dim: usize,
}

pub fn model_dir() -> PathBuf {
    paths::quantanote_dir().join("models").join(MODEL_ID)
}

pub fn model_files_present() -> bool {
    let dir = model_dir();
    MODEL_FILES.iter().all(|name| dir.join(name).is_file())
}

/// 从本地目录导入模型文件（离线环境无法联网下载时使用）。
/// 所需三个文件齐备才复制，任一缺失直接报错不产生半成品目录。
pub fn import_model_from_dir(source_dir: &str) -> Result<(), AppError> {
    let source = PathBuf::from(source_dir);
    for name in MODEL_FILES {
        if !source.join(name).is_file() {
            return Err(AppError::Validation(format!(
                "所选目录缺少模型文件: {}（需要 model.safetensors / tokenizer.json / config.json）",
                name
            )));
        }
    }
    let target = model_dir();
    std::fs::create_dir_all(&target).map_err(|e| AppError::Io(e.to_string()))?;
    for name in MODEL_FILES {
        std::fs::copy(source.join(name), target.join(name))
            .map_err(|e| AppError::Io(format!("复制 {} 失败: {}", name, e)))?;
    }
    Ok(())
}

/// 批量索引（重建/差量补建）的取消标志：置位后循环在当前篇完成后提前返回。
static INDEXING_CANCELLED: AtomicBool = AtomicBool::new(false);

/// 请求取消正在进行的批量索引；返回是否成功置位。
pub fn request_cancel_indexing() -> bool {
    !INDEXING_CANCELLED.swap(true, Ordering::SeqCst)
}

fn indexing_cancelled() -> bool {
    INDEXING_CANCELLED.load(Ordering::SeqCst)
}

fn clear_indexing_cancel() {
    INDEXING_CANCELLED.store(false, Ordering::SeqCst);
}

/// 解析下载源列表（按优先级）：用户显式配置的镜像排最前，随后默认源，
/// 最后 hf-mirror 兜底——保证任一源不可达时自动切换下一个。
fn resolve_download_sources(mirror: Option<&str>) -> Vec<String> {
    let mut sources: Vec<String> = Vec::new();
    let has_mirror = mirror
        .map(|value| !value.trim().trim_end_matches('/').is_empty())
        .unwrap_or(false);
    if let Some(value) = mirror {
        let trimmed = value.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            if trimmed.ends_with("/resolve/main") || trimmed.contains("/resolve/") {
                sources.push(trimmed.to_string());
            } else {
                // 形如 https://hf-mirror.com：镜像站点直接拼模型路径
                sources.push(format!("{}/BAAI/{}/resolve/main", trimmed, MODEL_ID));
            }
        }
    }
    sources.push(HF_BASE.to_string());
    if !has_mirror {
        // 用户未指定有效镜像时自动追加国内镜像兜底；指定过则尊重用户选择不重复追加
        sources.push(HF_MIRROR_FALLBACK.to_string());
    }
    sources.dedup();
    sources
}

/// 模型下载取消标志：置位后当前分块写入完成即停止（.part 已落盘，续传安全）。
static DOWNLOAD_CANCELLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 请求取消模型下载；返回是否成功置位（true = 之前未在取消状态）。
pub fn cancel_model_download() -> bool {
    !DOWNLOAD_CANCELLED.swap(true, std::sync::atomic::Ordering::SeqCst)
}

fn download_cancelled() -> bool {
    DOWNLOAD_CANCELLED.load(std::sync::atomic::Ordering::SeqCst)
}

/// 取消信号：多源/重试循环里需要立即终止整体而非切换下一个源。

/// 单文件单源下载一次（含断点续传与校验）。
async fn download_file_once(
    client: &reqwest::Client,
    base: &str,
    filename: &str,
    dir: &std::path::Path,
    on_progress: &impl Fn(&str, u64, u64),
) -> Result<(), AppError> {
    use std::io::Write;
    let url = format!("{}/{}", base, filename);
    let part_path = dir.join(format!("{}.part", filename));

    // 断点续传：.part 已有字节 → Range 请求追加
    let existing: u64 = part_path.metadata().map(|m| m.len()).unwrap_or(0);
    let mut request = client.get(&url);
    if existing > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={}-", existing));
    }
    let response = request
        .send()
        .await
        .map_err(|e| AppError::SyncError(format!("连接失败: {}", e)))?;
    if !response.status().is_success() {
        return Err(AppError::SyncError(format!(
            "HTTP {}",
            response.status().as_u16()
        )));
    }
    let status = response.status();
    // Content-Range: bytes <start>-<end>/<total>；200 响应表示服务器忽略 Range，整体重写
    let (total, mut downloaded) = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        let content_range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next().map(str::to_string))
            .and_then(|total| total.parse::<u64>().ok())
            .unwrap_or(0);
        (content_range, existing)
    } else {
        (response.content_length().unwrap_or(0), 0)
    };
    on_progress(filename, downloaded, total);

    let mut file = if status == reqwest::StatusCode::PARTIAL_CONTENT && existing > 0 {
        std::fs::OpenOptions::new()
            .append(true)
            .open(&part_path)
            .map_err(|e| AppError::Io(e.to_string()))?
    } else {
        std::fs::File::create(&part_path).map_err(|e| AppError::Io(e.to_string()))?
    };

    let mut stream = response;
    let mut buffer = Vec::new();
    loop {
        if download_cancelled() {
            drop(file);
            return Err(AppError::Validation("模型下载已取消".to_string()));
        }
        let chunk = match stream.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => {
                return Err(AppError::SyncError(format!(
                    "传输中断（.part 已保留，可续传）: {}",
                    e
                )))
            }
        };
        buffer.extend_from_slice(&chunk);
        if buffer.len() >= 64 * 1024 {
            file.write_all(&buffer)
                .map_err(|e| AppError::Io(e.to_string()))?;
            downloaded += buffer.len() as u64;
            buffer.clear();
            on_progress(filename, downloaded, total);
        }
    }
    if !buffer.is_empty() {
        file.write_all(&buffer)
            .map_err(|e| AppError::Io(e.to_string()))?;
        downloaded += buffer.len() as u64;
        on_progress(filename, downloaded, total);
    }
    drop(file);

    // 完整性校验：实际字节数与服务器声明一致
    if total > 0 && downloaded != total {
        return Err(AppError::SyncError(format!(
            "完整性校验失败（{} / {} 字节）",
            downloaded, total
        )));
    }
    std::fs::rename(&part_path, &dir.join(filename)).map_err(|e| AppError::Io(e.to_string()))?;
    Ok(())
}

/// 单文件多源多尝试下载：任一源成功即返回；用户取消立即整体终止。
async fn download_file_resilient(
    client: &reqwest::Client,
    sources: &[String],
    filename: &str,
    dir: &std::path::Path,
    on_progress: &impl Fn(&str, u64, u64),
) -> Result<(), AppError> {
    let mut last_error = String::new();
    for (source_index, base) in sources.iter().enumerate() {
        for attempt in 1..=DOWNLOAD_ATTEMPTS_PER_SOURCE {
            match download_file_once(client, base, filename, dir, on_progress).await {
                Ok(()) => return Ok(()),
                Err(AppError::Validation(message)) if message.contains("已取消") => {
                    return Err(AppError::Validation(message));
                }
                Err(error) => {
                    last_error = format!(
                        "源{}({}) 第{}次: {}",
                        source_index + 1,
                        base,
                        attempt,
                        error
                    );
                    log::warn!("模型 {} 下载尝试失败 — {}", filename, last_error);
                    // 小退避后同源重试；.part 续传使重试成本低
                    tokio::time::sleep(std::time::Duration::from_millis(
                        DOWNLOAD_SOURCE_RETRY_DELAY_MS,
                    ))
                    .await;
                    if download_cancelled() {
                        return Err(AppError::Validation("模型下载已取消".to_string()));
                    }
                }
            }
        }
    }
    Err(AppError::SyncError(format!(
        "模型 {} 在全部 {} 个源下载失败，最后错误: {}（可在设置中配置镜像源后重试）",
        filename,
        sources.len(),
        last_error
    )))
}

/// 下载模型三件套（流式 + 进度回调 + 断点续传 + 可取消 + 多源回退重试）。
///
/// - 源优先级：用户配置的镜像 → HuggingFace → hf-mirror 兜底（每源自动重试 2 次）；
/// - 续传：`.part` 已有字节时发 Range 请求追加（服务器不支持 Range 返回 200 则整体重写）；
/// - 取消：置位后停止（文件保留，下次续传）；
/// - 校验：完成后比对字节数与服务器 Content-Length。
pub async fn download_model(
    mirror: Option<String>,
    on_progress: impl Fn(&str, u64, u64),
) -> Result<(), AppError> {
    DOWNLOAD_CANCELLED.store(false, std::sync::atomic::Ordering::SeqCst);
    let sources = resolve_download_sources(mirror.as_deref());
    let dir = model_dir();
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Io(e.to_string()))?;
    let client = reqwest::Client::builder()
        // 连接/读取阶段分别限时；不设总超时——大文件弱网下载耗时不可预估
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|e| AppError::Io(e.to_string()))?;

    for filename in MODEL_FILES {
        if dir.join(filename).is_file() {
            continue;
        }
        download_file_resilient(&client, &sources, filename, &dir, &on_progress).await?;
    }
    Ok(())
}

/// 正文分块：剥 frontmatter → 按空行分段 → 聚合到 ~MAX_CHUNK_CHARS，超长段落硬切，上限 16 块。
pub fn split_into_chunks(content: &str) -> Vec<String> {
    let body = crate::services::markdown_io_service::strip_markdown_frontmatter(content);
    let text = body.trim();
    if text.is_empty() {
        return Vec::new();
    }

    let mut paragraphs: Vec<String> = text
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .flat_map(|paragraph| {
            if paragraph.chars().count() <= MAX_CHUNK_CHARS {
                vec![paragraph.to_string()]
            } else {
                // 超长段落：按行聚合，单行仍超限则硬切
                let mut slices = Vec::new();
                let mut current = String::new();
                let flush = |current: &mut String, slices: &mut Vec<String>| {
                    while current.chars().count() > MAX_CHUNK_CHARS
                        && slices.len() < MAX_CHUNKS_PER_ITEM
                    {
                        let head: String = current.chars().take(MAX_CHUNK_CHARS).collect();
                        slices.push(head);
                        if slices.len() == MAX_CHUNKS_PER_ITEM {
                            current.clear();
                            return;
                        }
                        let rest: String = current.chars().skip(MAX_CHUNK_CHARS).collect();
                        *current = rest;
                    }
                    if !current.trim().is_empty() {
                        slices.push(current.trim().to_string());
                        current.clear();
                    }
                };
                for line in paragraph.split_inclusive('\n') {
                    if slices.len() >= MAX_CHUNKS_PER_ITEM {
                        break;
                    }
                    if current.chars().count() + line.chars().count() > MAX_CHUNK_CHARS
                        && !current.is_empty()
                    {
                        flush(&mut current, &mut slices);
                    }
                    current.push_str(line);
                }
                if !current.is_empty() {
                    flush(&mut current, &mut slices);
                }
                slices
            }
        })
        .take(MAX_CHUNKS_PER_ITEM * MAX_CHUNK_CHARS)
        .collect();

    // 聚合相邻段落到块
    let mut chunks: Vec<String> = Vec::new();
    let mut buffer = String::new();
    for paragraph in paragraphs.drain(..) {
        let paragraph_len = paragraph.chars().count();
        let buffer_len = buffer.chars().count();
        if buffer_len > 0 && buffer_len + paragraph_len + 1 > MAX_CHUNK_CHARS {
            chunks.push(buffer.clone());
            buffer.clear();
        }
        if buffer.is_empty() {
            buffer = paragraph;
        } else {
            buffer.push('\n');
            buffer.push_str(&paragraph);
        }
    }
    if !buffer.is_empty() {
        chunks.push(buffer);
    }

    chunks.truncate(MAX_CHUNKS_PER_ITEM);
    chunks
}

// ---------- 推理运行时 ----------

struct EmbeddingRuntime {
    model: candle_transformers::models::bert::BertModel,
    tokenizer: Tokenizer,
}

static RUNTIME: OnceLock<Mutex<Option<EmbeddingRuntime>>> = OnceLock::new();
static RUNTIME_READY: AtomicBool = AtomicBool::new(false);
static MODEL_LOAD_LOCK: Mutex<()> = Mutex::new(());
static INDEXING_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn indexing_active() -> bool {
    INDEXING_ACTIVE.load(Ordering::SeqCst)
}

struct IndexingGuard;
impl IndexingGuard {
    fn acquire() -> Result<Self, AppError> {
        INDEXING_ACTIVE
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| AppError::Validation("索引任务正在进行中".to_string()))?;
        clear_indexing_cancel();
        Ok(Self)
    }
}
impl Drop for IndexingGuard {
    fn drop(&mut self) {
        INDEXING_ACTIVE.store(false, Ordering::SeqCst);
    }
}

fn runtime_cell() -> &'static Mutex<Option<EmbeddingRuntime>> {
    RUNTIME.get_or_init(|| Mutex::new(None))
}

pub fn runtime_ready() -> bool {
    RUNTIME_READY.load(Ordering::Acquire)
}

/// 从磁盘加载模型（幂等；已加载则跳过）。调用方应在 blocking 线程调用。
pub fn load_runtime() -> Result<(), AppError> {
    if runtime_ready() {
        return Ok(());
    }
    let _load_guard = MODEL_LOAD_LOCK
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    if runtime_ready() {
        return Ok(());
    }
    if !model_files_present() {
        return Err(AppError::Validation(
            "向量模型尚未下载，请先在设置 → AI 服务中下载模型".to_string(),
        ));
    }
    let dir = model_dir();
    let device = candle_core::Device::Cpu;
    let config_file = std::fs::File::open(dir.join("config.json"))
        .map_err(|e| AppError::Io(format!("读取模型配置失败: {}", e)))?;
    let config: candle_transformers::models::bert::Config = serde_json::from_reader(config_file)
        .map_err(|e| AppError::SyncError(format!("解析模型配置失败: {}", e)))?;
    let weights = dir.join("model.safetensors");
    let vb = unsafe {
        candle_nn::VarBuilder::from_mmaped_safetensors(&[weights], candle_core::DType::F32, &device)
    }
    .map_err(|e| AppError::SyncError(format!("加载模型权重失败: {}", e)))?;
    let model = candle_transformers::models::bert::BertModel::load(vb, &config)
        .map_err(|e| AppError::SyncError(format!("初始化模型失败: {}", e)))?;

    let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
        .map_err(|e| AppError::SyncError(format!("加载分词器失败: {}", e)))?;
    use tokenizers::{PaddingDirection, PaddingParams, TruncationParams};
    let padding = PaddingParams {
        strategy: tokenizers::PaddingStrategy::BatchLongest,
        direction: PaddingDirection::Right,
        pad_id: 0,
        pad_token: "[PAD]".to_string(),
        ..Default::default()
    };
    let truncation = TruncationParams {
        max_length: 512,
        ..Default::default()
    };
    tokenizer
        .with_padding(Some(padding))
        .with_truncation(Some(truncation))
        .map_err(|e| AppError::SyncError(format!("配置分词器失败: {}", e)))?;

    let mut guard = runtime_cell()
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    *guard = Some(EmbeddingRuntime { model, tokenizer });
    RUNTIME_READY.store(true, Ordering::Release);
    Ok(())
}

/// 批量嵌入（CLS pooling + L2 归一化）。blocking 调用；单批上限 16 条。
pub fn embed_texts_blocking(texts: &[String]) -> Result<Vec<Vec<f32>>, AppError> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    load_runtime()?;
    let guard = runtime_cell()
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let runtime = guard
        .as_ref()
        .ok_or_else(|| AppError::SyncError("向量模型未加载".to_string()))?;

    let mut results = Vec::with_capacity(texts.len());
    for batch in texts.chunks(16) {
        let encodings = runtime
            .tokenizer
            .encode_batch(batch.to_vec(), true)
            .map_err(|e| AppError::SyncError(format!("分词失败: {}", e)))?;
        let max_len = encodings
            .iter()
            .map(|encoding| encoding.get_ids().len())
            .max()
            .unwrap_or(1);
        let mut ids = Vec::with_capacity(encodings.len() * max_len);
        let mut mask = Vec::with_capacity(encodings.len() * max_len);
        for encoding in &encodings {
            let encoding_ids = encoding.get_ids();
            let encoding_mask = encoding.get_attention_mask();
            ids.extend_from_slice(encoding_ids);
            mask.extend_from_slice(encoding_mask);
            for _ in encoding_ids.len()..max_len {
                ids.push(0);
                mask.push(0);
            }
        }
        let input_ids = candle_core::Tensor::from_vec(
            ids,
            (encodings.len(), max_len),
            &candle_core::Device::Cpu,
        )
        .map_err(|e| AppError::SyncError(format!("构建输入失败: {}", e)))?;
        let attention_mask = candle_core::Tensor::from_vec(
            mask,
            (encodings.len(), max_len),
            &candle_core::Device::Cpu,
        )
        .map_err(|e| AppError::SyncError(format!("构建注意力掩码失败: {}", e)))?;
        let token_type_ids = input_ids
            .zeros_like()
            .map_err(|e| AppError::SyncError(format!("构建类型张量失败: {}", e)))?;

        let hidden = runtime
            .model
            .forward(&input_ids, &token_type_ids, Some(&attention_mask))
            .map_err(|e| AppError::SyncError(format!("模型推理失败: {}", e)))?;
        // CLS pooling: [batch, seq, hidden] → [batch, hidden]
        let cls = hidden
            .narrow(1, 0, 1)
            .and_then(|t| t.squeeze(1))
            .map_err(|e| AppError::SyncError(format!("CLS 提取失败: {}", e)))?;
        let vectors = cls
            .to_vec2::<f32>()
            .map_err(|e| AppError::SyncError(format!("读取嵌入结果失败: {}", e)))?;
        for mut vector in vectors {
            let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for value in vector.iter_mut() {
                    *value /= norm;
                }
            }
            results.push(vector);
        }
    }
    Ok(results)
}

// ---------- 索引操作 ----------

fn f32_vec_to_bytes(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

pub fn remove_item_embeddings(db: &DbState, item_id: &str) -> Result<(), AppError> {
    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    conn.execute(
        "DELETE FROM item_embeddings WHERE item_id = ?1",
        rusqlite::params![item_id],
    )
    .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

/// 为单篇笔记重建向量（标题并入首块提升召回）。返回块数。
/// frontmatter 标记 `rag: false` 的笔记不参与全库问答：清掉已有向量并返回 0。
pub fn index_item_blocking(
    db: &DbState,
    item_id: &str,
    title: &str,
    content: &str,
) -> Result<usize, AppError> {
    Ok(index_item_with_progress(db, item_id, title, content, |_, _| true)?.unwrap_or(0))
}

fn embed_inputs_incrementally(
    inputs: &[String],
    mut embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>, AppError>,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<Option<Vec<Vec<f32>>>, AppError> {
    let mut vectors = Vec::with_capacity(inputs.len());
    if !progress(0, inputs.len()) {
        return Ok(None);
    }
    for input in inputs {
        vectors.extend(embed(std::slice::from_ref(input))?);
        if !progress(vectors.len(), inputs.len()) {
            return Ok(None);
        }
    }
    Ok(Some(vectors))
}

fn index_item_with_progress(
    db: &DbState,
    item_id: &str,
    title: &str,
    content: &str,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<Option<usize>, AppError> {
    if crate::services::markdown_io_service::note_rag_disabled(content) {
        remove_item_embeddings(db, item_id)?;
        return Ok(Some(0));
    }
    let chunks = split_into_chunks(content);
    if chunks.is_empty() {
        remove_item_embeddings(db, item_id)?;
        return Ok(Some(0));
    }
    let mut inputs: Vec<String> = Vec::with_capacity(chunks.len());
    for (index, chunk) in chunks.iter().enumerate() {
        if index == 0 {
            inputs.push(format!("{}\n{}", title, chunk));
        } else {
            inputs.push(chunk.clone());
        }
    }
    let Some(vectors) = embed_inputs_incrementally(&inputs, embed_texts_blocking, progress)? else {
        return Ok(None);
    };
    replace_item_embeddings(db, item_id, &inputs, &vectors)?;
    Ok(Some(vectors.len()))
}

fn replace_item_embeddings(
    db: &DbState,
    item_id: &str,
    inputs: &[String],
    vectors: &[Vec<f32>],
) -> Result<(), AppError> {
    let mut conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let transaction = conn
        .transaction()
        .map_err(|e| AppError::Database(e.to_string()))?;
    transaction
        .execute(
            "DELETE FROM item_embeddings WHERE item_id = ?1",
            rusqlite::params![item_id],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
    let now = chrono::Utc::now().to_rfc3339();
    for (index, vector) in vectors.iter().enumerate() {
        transaction.execute(
            "INSERT INTO item_embeddings (id, item_id, chunk_index, embedding, chunk_text, model_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                new_id("emb"),
                item_id,
                index as i64,
                f32_vec_to_bytes(vector),
                inputs[index],
                MODEL_ID,
                now
            ],
        )
        .map_err(|e| AppError::Database(e.to_string()))?;
    }
    transaction
        .commit()
        .map_err(|e| AppError::Database(e.to_string()))?;
    Ok(())
}

pub fn embedding_status(db: &DbState) -> EmbeddingStatus {
    let (indexed_items, chunk_count) = db
        .conn
        .lock()
        .ok()
        .and_then(|conn| {
            let items: i64 = conn
                .query_row(
                    "SELECT COUNT(DISTINCT item_id) FROM item_embeddings",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            let chunks: i64 = conn
                .query_row("SELECT COUNT(*) FROM item_embeddings", [], |row| row.get(0))
                .unwrap_or(0);
            Some((items, chunks))
        })
        .unwrap_or((0, 0));
    EmbeddingStatus {
        model_downloaded: model_files_present(),
        runtime_ready: runtime_ready(),
        indexing: indexing_active(),
        indexed_items,
        chunk_count,
        model_id: MODEL_ID.to_string(),
        dim: EMBEDDING_DIM,
    }
}

/// 单篇笔记的索引详情。
#[derive(Debug, Clone, Serialize)]
pub struct EmbeddingItemDetail {
    pub item_id: String,
    pub title: String,
    /// 向量块数；0 = 未索引
    pub chunk_count: i64,
    /// 最后一次索引时间；空 = 未索引
    pub last_indexed_at: String,
    /// frontmatter rag:false 被排除出全库问答
    pub rag_disabled: bool,
}

#[derive(Debug, Serialize)]
pub struct EmbeddingIndexDetail {
    pub items: Vec<EmbeddingItemDetail>,
    pub indexed_count: usize,
    pub missing_count: usize,
    pub excluded_count: usize,
    pub total_chunks: i64,
}

/// 全库索引详情：每篇笔记（回收站除外）的索引状态聚合，供"知识库"分区展示。
pub fn embedding_index_detail(db: &DbState) -> Result<EmbeddingIndexDetail, AppError> {
    let mut items: Vec<EmbeddingItemDetail> = Vec::new();
    let mut total_chunks: i64 = 0;
    let rows = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                // 只取 content 前 1024 字符：rag_disabled 解析仅需要 frontmatter 区，
                // 避免大库下把全部正文拉进内存
                "SELECT i.id, i.title, substr(i.content, 1, 1024),
                    COALESCE(agg.chunk_count, 0),
                    COALESCE(agg.last_indexed_at, '')
             FROM items i
             LEFT JOIN (
                 SELECT item_id, COUNT(*) AS chunk_count, MAX(updated_at) AS last_indexed_at
                 FROM item_embeddings WHERE model_id = ?1
                 GROUP BY item_id
             ) agg ON agg.item_id = i.id
             WHERE i.deleted_at IS NULL
             ORDER BY agg.last_indexed_at DESC, i.updated_at DESC",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(rusqlite::params![MODEL_ID], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Database(e.to_string()))?
    };
    for (item_id, title, content, chunk_count, last_indexed_at) in rows {
        let rag_disabled = crate::services::markdown_io_service::note_rag_disabled(&content);
        total_chunks += chunk_count;
        items.push(EmbeddingItemDetail {
            item_id,
            title,
            chunk_count,
            last_indexed_at,
            rag_disabled,
        });
    }

    let excluded_count = items.iter().filter(|item| item.rag_disabled).count() as usize;
    let indexed_count = items
        .iter()
        .filter(|item| !item.rag_disabled && item.chunk_count > 0)
        .count();
    let missing_count = items
        .iter()
        .filter(|item| !item.rag_disabled && item.chunk_count == 0)
        .count();
    Ok(EmbeddingIndexDetail {
        items,
        indexed_count,
        missing_count,
        excluded_count,
        total_chunks,
    })
}

/// 批量索引结果：已索引笔记数与是否被用户取消。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct IndexRunOutcome {
    pub indexed: usize,
    pub cancelled: bool,
    /// 索引失败（跳过）的笔记数，用于 UI 提示用户查看日志
    #[serde(default)]
    pub failed: usize,
}

/// 同步后的增量索引：对拉取受影响的笔记逐篇重建向量（runtime 未加载时整体跳过）。
///
/// 供同步引擎在 apply 拉取记录后调用（后台 spawn_blocking），失败仅记日志不中断同步。
/// 返回 (已索引, 已清理)。
pub fn sync_index_for_items_blocking(
    db: &DbState,
    item_ids: &[String],
) -> Result<(usize, usize), AppError> {
    if !runtime_ready() {
        return Ok((0, 0));
    }
    let mut indexed = 0usize;
    let mut removed = 0usize;
    for item_id in item_ids {
        // 不存在或已入回收站的笔记：清理向量
        let row: Option<(String, String)> = {
            let conn = db
                .conn
                .lock()
                .map_err(|e| AppError::Database(e.to_string()))?;
            conn.query_row(
                "SELECT title, content FROM items
                 WHERE id = ?1 AND deleted_at IS NULL AND TRIM(COALESCE(content, '')) != ''",
                rusqlite::params![item_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .ok()
        };
        let outcome = match row {
            Some((title, content)) => {
                index_item_blocking(db, item_id, &title, &content).map(|chunks| {
                    if chunks > 0 {
                        "indexed"
                    } else {
                        "removed"
                    }
                })
            }
            None => remove_item_embeddings(db, item_id).map(|_| "removed"),
        };
        match outcome {
            Ok("indexed") => indexed += 1,
            Ok("removed") => removed += 1,
            Ok(_) => {}
            Err(error) => log::warn!("同步后笔记 {} 向量索引失败: {}", item_id, error),
        }
    }
    Ok((indexed, removed))
}

/// 全量重建向量索引（回收站除外），逐篇回调进度；支持取消（当前篇完成后停止）。
pub fn rebuild_all_blocking(
    db: &DbState,
    mut on_progress: impl FnMut(usize, usize, usize, usize),
) -> Result<IndexRunOutcome, AppError> {
    let _indexing_guard = IndexingGuard::acquire()?;
    load_runtime()?;
    let items: Vec<(String, String, String)> = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT id, title, content FROM items
                 WHERE deleted_at IS NULL AND (content IS NOT NULL AND TRIM(content) != '')
                 ORDER BY created_at ASC",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Database(e.to_string()))?
    };

    let total = items.len();
    on_progress(0, total, 0, 0);
    let mut indexed = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;
    for (index, (item_id, title, content)) in items.into_iter().enumerate() {
        if indexing_cancelled() {
            cancelled = true;
            break;
        }
        match index_item_with_progress(db, &item_id, &title, &content, |chunk, chunks| {
            on_progress(index, total, chunk, chunks);
            !indexing_cancelled()
        }) {
            Ok(Some(chunks)) => {
                if chunks > 0 {
                    indexed += 1;
                }
            }
            Ok(None) => {
                cancelled = true;
                break;
            }
            Err(error) => {
                failed += 1;
                log::warn!("笔记 {} 向量索引失败: {}", item_id, error);
            }
        }
        on_progress(index + 1, total, 0, 0);
    }
    Ok(IndexRunOutcome {
        indexed,
        cancelled,
        failed,
    })
}

/// 差量补建：仅为"未删除且有内容、但当前模型尚无向量"的笔记补索引。
/// 用于开启 RAG 或模型下载完成后，自动补齐关闭期间创建/编辑漏掉的笔记。
/// 模型未就绪时静默返回（indexed=0），不视为错误。
pub fn reindex_missing_blocking(
    db: &DbState,
    mut on_progress: impl FnMut(usize, usize, usize, usize),
) -> Result<IndexRunOutcome, AppError> {
    let _indexing_guard = IndexingGuard::acquire()?;
    if !model_files_present() {
        return Ok(IndexRunOutcome {
            indexed: 0,
            cancelled: false,
            failed: 0,
        });
    }
    load_runtime()?;
    let items: Vec<(String, String, String)> = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        let mut stmt = conn
            .prepare(
                "SELECT i.id, i.title, i.content
                 FROM items i
                 LEFT JOIN item_embeddings e ON e.item_id = i.id AND e.model_id = ?1
                 WHERE i.deleted_at IS NULL AND e.item_id IS NULL
                   AND (i.content IS NOT NULL AND TRIM(i.content) != '')
                 ORDER BY i.created_at ASC",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map(rusqlite::params![MODEL_ID], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| AppError::Database(e.to_string()))?
    };

    let total = items.len();
    on_progress(0, total, 0, 0);
    let mut indexed = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;
    for (index, (item_id, title, content)) in items.into_iter().enumerate() {
        if indexing_cancelled() {
            cancelled = true;
            break;
        }
        match index_item_with_progress(db, &item_id, &title, &content, |chunk, chunks| {
            on_progress(index, total, chunk, chunks);
            !indexing_cancelled()
        }) {
            Ok(Some(chunks)) => {
                if chunks > 0 {
                    indexed += 1;
                }
            }
            Ok(None) => {
                cancelled = true;
                break;
            }
            Err(error) => {
                failed += 1;
                log::warn!("笔记 {} 差量补建失败: {}", item_id, error);
            }
        }
        on_progress(index + 1, total, 0, 0);
    }
    Ok(IndexRunOutcome {
        indexed,
        cancelled,
        failed,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn incremental_embedding_can_cancel_without_returning_partial_vectors() {
        let inputs = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let mut calls = 0;
        let mut updates = Vec::new();
        let result = super::embed_inputs_incrementally(
            &inputs,
            |batch| {
                calls += 1;
                assert_eq!(batch.len(), 1);
                Ok(vec![vec![1.0]])
            },
            |current, total| {
                updates.push((current, total));
                current < 2
            },
        )
        .unwrap();
        assert!(result.is_none());
        assert_eq!(calls, 2);
        assert_eq!(updates, vec![(0, 3), (1, 3), (2, 3)]);
    }

    #[test]
    fn very_long_single_line_stops_at_the_chunk_limit() {
        let input = "长".repeat(2_000_000);
        let chunks = super::split_into_chunks(&input);
        assert_eq!(chunks.len(), super::MAX_CHUNKS_PER_ITEM);
        assert!(chunks
            .iter()
            .all(|chunk| chunk.chars().count() == super::MAX_CHUNK_CHARS));
    }

    #[test]
    #[ignore = "需要本地已下载的 embedding 模型，手动运行验证真实推理"]
    fn local_model_inference_smoke() {
        let vectors =
            super::embed_texts_blocking(&["这是一条用于测试的笔记。".to_string()]).unwrap();
        assert_eq!(vectors.len(), 1);
        assert_eq!(vectors[0].len(), super::EMBEDDING_DIM);
        assert!(vectors[0].iter().all(|value| value.is_finite()));
        let db = crate::test_support::test_db();
        let content = "测试".repeat(250);
        let item = crate::services::item_service::create_item(
            &db,
            "模型验证".into(),
            "note".into(),
            Some(content.clone()),
        )
        .unwrap();
        let start = std::time::Instant::now();
        let count = super::index_item_blocking(&db, &item.id, &item.title, &content).unwrap();
        eprintln!("单块真实模型索引耗时: {:?}", start.elapsed());
        assert_eq!(count, 1);
        let conn = db.conn.lock().unwrap();
        let stored: i64 = conn
            .query_row(
                "SELECT count(*) FROM item_embeddings WHERE item_id = ?1",
                [&item.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, 1);
    }
    #[test]
    fn replacing_embeddings_rolls_back_on_insert_failure() {
        let db = crate::test_support::test_db();
        let item = crate::services::item_service::create_item(
            &db,
            "测试".into(),
            "note".into(),
            Some("内容".into()),
        )
        .unwrap();
        super::replace_item_embeddings(&db, &item.id, &["old".into()], &[vec![1.0]]).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute_batch("CREATE TRIGGER reject_embedding BEFORE INSERT ON item_embeddings BEGIN SELECT RAISE(ABORT, 'rejected'); END;").unwrap();
        }
        assert!(
            super::replace_item_embeddings(&db, &item.id, &["new".into()], &[vec![2.0]]).is_err()
        );
        let conn = db.conn.lock().unwrap();
        let content: String = conn
            .query_row(
                "SELECT chunk_text FROM item_embeddings WHERE item_id = ?1",
                [&item.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(content, "old");
    }
    #[test]
    fn status_does_not_wait_for_inference_lock() {
        let db = crate::test_support::test_db();
        let guard = super::runtime_cell().lock().unwrap();
        let started = std::time::Instant::now();
        let _ = super::embedding_status(&db);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        drop(guard);
    }

    #[test]
    fn batch_index_guard_rejects_overlap_and_releases() {
        let guard = super::IndexingGuard::acquire().unwrap();
        assert!(super::IndexingGuard::acquire().is_err());
        drop(guard);
        assert!(super::IndexingGuard::acquire().is_ok());
    }
    use super::*;

    #[test]
    fn split_chunks_respects_limits() {
        let content = "---\nstatus: inbox\n---\n\n第一段内容。\n\n第二段内容。";
        let chunks = split_into_chunks(content);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].contains("第一段内容"));
        assert!(!chunks[0].contains("status"));

        let long: String = "段落。".repeat(600);
        let content = format!("{}\n\n{}", long, long);
        let chunks = split_into_chunks(&content);
        assert!(chunks.len() >= 2);
        assert!(chunks.len() <= MAX_CHUNKS_PER_ITEM);
        for chunk in &chunks {
            // 单段超长时允许块内多段聚合，但任何块不超过上限的 1.5 倍
            assert!(chunk.chars().count() <= MAX_CHUNK_CHARS * 3 / 2 + 8);
        }
    }

    #[test]
    fn split_chunks_empty_content() {
        assert!(split_into_chunks("").is_empty());
        assert!(split_into_chunks("---\nstatus: inbox\n---\n").is_empty());
    }

    #[test]
    fn download_sources_priority_and_fallback() {
        // 用户镜像优先，未指定时追加 hf-mirror 兜底
        assert_eq!(
            resolve_download_sources(Some("https://hf-mirror.com")),
            vec![
                format!("https://hf-mirror.com/BAAI/{}/resolve/main", MODEL_ID),
                HF_BASE.to_string()
            ]
        );
        assert_eq!(
            resolve_download_sources(None),
            vec![HF_BASE.to_string(), HF_MIRROR_FALLBACK.to_string()]
        );
        // 完整 resolve 路径原样使用；镜像已包含 hf-mirror 时不重复追加
        assert_eq!(
            resolve_download_sources(Some(
                "https://example.com/BAAI/bge-small-zh-v1.5/resolve/main/"
            )),
            vec![
                "https://example.com/BAAI/bge-small-zh-v1.5/resolve/main".to_string(),
                HF_BASE.to_string(),
            ]
        );
        assert_eq!(
            resolve_download_sources(Some(
                "https://hf-mirror.com/BAAI/bge-small-zh-v1.5/resolve/main"
            )),
            vec![HF_MIRROR_FALLBACK.to_string(), HF_BASE.to_string()]
        );
        // 空字符串等同未指定
        assert_eq!(
            resolve_download_sources(Some("   ")),
            vec![HF_BASE.to_string(), HF_MIRROR_FALLBACK.to_string()]
        );
    }

    #[test]
    fn bytes_roundtrip() {
        let vector = vec![0.5f32, -1.25, 3.0];
        let bytes = f32_vec_to_bytes(&vector);
        assert_eq!(bytes.len(), 12);
        let restored: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect();
        assert_eq!(restored, vector);
    }

    #[test]
    fn index_detail_groups_by_state() {
        let db = crate::test_support::test_db();
        // 已索引（模拟：手工插入向量行）
        let indexed = crate::services::item_service::create_item(
            &db,
            "已索引笔记".to_string(),
            "note".to_string(),
            Some("有内容".to_string()),
        )
        .unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO item_embeddings (id, item_id, chunk_index, embedding, chunk_text, model_id, updated_at)
                 VALUES ('emb-1', ?1, 0, x'00', '块文本', ?2, '2026-11-01T00:00:00Z'),
                        ('emb-2', ?1, 1, x'00', '块文本2', ?2, '2026-11-01T00:00:00Z')",
                rusqlite::params![indexed.id, MODEL_ID],
            )
            .unwrap();
        }
        // 未索引（无向量）
        crate::services::item_service::create_item(
            &db,
            "未索引笔记".to_string(),
            "note".to_string(),
            Some("内容".to_string()),
        )
        .unwrap();
        // 已排除（rag:false）
        crate::services::item_service::create_item(
            &db,
            "排除笔记".to_string(),
            "note".to_string(),
            Some("---\nrag: false\n---\n私密".to_string()),
        )
        .unwrap();
        // 回收站（应被忽略）
        let trashed = crate::services::item_service::create_item(
            &db,
            "回收站笔记".to_string(),
            "note".to_string(),
            Some("内容".to_string()),
        )
        .unwrap();
        crate::services::item_service::delete_item(&db, &trashed.id).unwrap();

        let detail = embedding_index_detail(&db).unwrap();
        assert_eq!(detail.items.len(), 3);
        assert_eq!(detail.indexed_count, 1);
        assert_eq!(detail.missing_count, 1);
        assert_eq!(detail.excluded_count, 1);
        assert_eq!(detail.total_chunks, 2);
        let indexed_item = detail
            .items
            .iter()
            .find(|item| item.title == "已索引笔记")
            .unwrap();
        assert_eq!(indexed_item.chunk_count, 2);
        assert_eq!(indexed_item.last_indexed_at, "2026-11-01T00:00:00Z");
        assert!(!indexed_item.rag_disabled);
        let excluded_item = detail
            .items
            .iter()
            .find(|item| item.title == "排除笔记")
            .unwrap();
        assert!(excluded_item.rag_disabled);
    }
}
