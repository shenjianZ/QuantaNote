import { invoke, Channel } from "@tauri-apps/api/core";

// Types
export interface AttachmentResult {
    id: string;
    item_id: string;
    filename: string;
    file_path: string;
    mime_type: string;
    file_size: number;
    content_hash: string;
    created_at: string;
}

export interface StorageIssue {
    path: string;
    attachmentId?: string;
    itemId?: string;
    filename?: string;
    sizeBytes: number;
    reason: string;
}

export interface StorageConsistencyReport {
    missingFiles: StorageIssue[];
    orphanFiles: StorageIssue[];
    brokenReferences: StorageIssue[];
    scannedFiles: number;
    storageBytes: number;
}

export interface TemplateDto {
    id: string;
    name: string;
    description: string;
    content: string;
    built_in: boolean;
    created_at: string;
    updated_at: string;
}

export async function getTemplates() {
    return invoke<TemplateDto[]>("get_templates");
}

export async function createTemplate(name: string, description: string, content: string) {
    return invoke<TemplateDto>("create_template", { name, description, content });
}

export async function updateTemplate(
    id: string,
    name: string,
    description: string,
    content: string,
) {
    return invoke<TemplateDto>("update_template", { id, name, description, content });
}

export async function deleteTemplate(id: string) {
    return invoke<void>("delete_template", { id });
}

// Item commands
export async function createItem(
    title: string,
    itemType: string,
    content?: string,
) {
    return invoke("create_item", { title, itemType, content: content ?? null });
}

export async function getItems(
    itemType?: string,
    limit?: number,
    offset?: number,
) {
    return invoke("get_items", {
        itemType: itemType ?? null,
        limit: limit ?? 50,
        offset: offset ?? 0,
    });
}

/** 全库（非回收站）条目总数。 */
export async function getItemCount() {
    return invoke<number>("get_item_count");
}

export async function getItem(id: string) {
    return invoke("get_item", { id });
}

export interface DailyRecordCountDto {
    date: string;
    count: number;
}

export async function getDailyNote(date: string) {
    return invoke<ItemDto | null>("get_daily_note", { date });
}

export async function getRecordDateCounts(startDate: string, endDate: string) {
    return invoke<DailyRecordCountDto[]>("get_record_date_counts", { startDate, endDate });
}

export async function updateItem(id: string, updates: Record<string, unknown>) {
    return invoke("update_item", { id, ...updates });
}

export async function deleteItem(id: string) {
    return invoke("delete_item", { id });
}

export async function getTrashItems() {
    return invoke<TrashItemDto[]>("get_trash_items");
}

export async function restoreItem(id: string) {
    return invoke<ItemDto>("restore_item", { id });
}

export async function permanentlyDeleteItem(id: string) {
    return invoke("permanently_delete_item", { id });
}

export async function cleanupTrash(olderThanDays?: number) {
    return invoke<number>("cleanup_trash", { olderThanDays: olderThanDays ?? 30 });
}

export async function permanentlyDeleteAllTrash() {
    return invoke<number>("permanently_delete_all_trash");
}

export async function getRecentItems(limit?: number) {
    return invoke("get_recent_items", { limit: limit ?? 20 });
}

export type SummaryMode = "auto" | "manual";

export async function regenerateSummary(itemId: string) {
    return invoke<ItemDto>("regenerate_summary", { id: itemId });
}

export interface AiConfig {
    enabled: boolean;
    endpoint: string;
    model: string;
    api_key_configured: boolean;
}

export async function getAiConfig() {
    return invoke<AiConfig>("get_ai_config");
}

export async function updateAiConfig(config: AiConfig) {
    return invoke("update_ai_config", { config });
}

export async function saveAiApiKey(apiKey: string) {
    return invoke("save_ai_api_key", { apiKey });
}

export async function clearAiApiKey() {
    return invoke("clear_ai_api_key");
}

export interface AiApiKeyInfo { id: string; name: string; active: boolean }
export function listAiApiKeys() { return invoke<AiApiKeyInfo[]>("list_ai_api_keys"); }
export function addAiApiKey(name: string, apiKey: string) { return invoke<void>("add_ai_api_key", { name, apiKey }); }
export function selectAiApiKey(id: string) { return invoke<void>("select_ai_api_key", { id }); }
export function deleteAiApiKey(id: string) { return invoke<void>("delete_ai_api_key", { id }); }

export async function generateAiSummary(title: string, content: string) {
    return invoke<string>("generate_ai_summary", { title, content });
}

export async function generateAiTagSuggestions(title: string, content: string) {
    return invoke<string[]>("generate_ai_tag_suggestions", { title, content });
}

export async function answerAiQuestion(title: string, content: string, question: string) {
    return invoke<string>("answer_ai_question", { title, content, question });
}

// --- AI 聊天（多轮流式会话） ---

export interface AiChatMessage {
    id: string;
    itemId: string;
    sessionId: string;
    role: "user" | "assistant";
    content: string;
    /** 回答引用的笔记清单（JSON 数组字符串，解析为 AiChatMessageRef[]；空串无引用） */
    refs?: string;
    createdAt: string;
}

export interface AiChatMessageRef {
    index: number;
    noteId: string;
    title: string;
}

export interface AiChatRetrievedNote {
    noteId: string;
    title: string;
    snippet: string;
    source: "vector" | "keyword" | "hybrid";
    refIndex: number;
    /** 向量余弦相似度（0~1）；纯关键词命中为 null */
    similarity?: number | null;
}

export interface AiChatSession {
    id: string;
    itemId: string;
    title: string;
    model: string;
    systemPrompt: string;
    temperature: number | null;
    createdAt: string;
    updatedAt: string;
}

export interface AiChatExtraNote {
    title: string;
    content: string;
    refIndex?: number;
    noteId?: string;
}

export interface AiChatSummary {
    sessionId: string;
    summary: string;
    summarizedUntil: string;
}

export type AiChatStreamEvent =
    | { type: "user_message"; message: AiChatMessage }
    | { type: "retrieved"; notes: AiChatRetrievedNote[] }
    | { type: "retrieval_missed"; failed: boolean }
    | { type: "chunk"; delta: string }
    | { type: "done"; message: AiChatMessage }
    | { type: "compressed"; summary: string; summarizedUntil: string };

export async function getAiModels() {
    return invoke<string[]>("get_ai_models");
}

export async function listAiChatSessions(itemId: string) {
    return invoke<AiChatSession[]>("list_ai_chat_sessions", { itemId });
}

export async function createAiChatSession(itemId: string, title?: string) {
    return invoke<AiChatSession>("create_ai_chat_session", { itemId, title: title ?? null });
}

export async function updateAiChatSession(
    sessionId: string,
    updates: { title?: string; model?: string; systemPrompt?: string; temperature?: number | null },
) {
    return invoke<AiChatSession>("update_ai_chat_session", {
        sessionId,
        title: updates.title ?? null,
        model: updates.model ?? null,
        systemPrompt: updates.systemPrompt ?? null,
        temperature: updates.temperature === undefined ? null : updates.temperature,
    });
}

export async function deleteAiChatSession(sessionId: string) {
    return invoke<void>("delete_ai_chat_session", { sessionId });
}

export async function getAiChatMessages(sessionId: string) {
    return invoke<AiChatMessage[]>("get_ai_chat_messages", { sessionId });
}

export async function deleteAiChatMessage(messageId: string) {
    return invoke<void>("delete_ai_chat_message", { messageId });
}

export async function getAiChatSummary(sessionId: string) {
    return invoke<AiChatSummary>("get_ai_chat_summary", { sessionId });
}

export async function clearAiChatMessages(sessionId: string) {
    return invoke<void>("clear_ai_chat_messages", { sessionId });
}

export async function compressAiChatMessages(sessionId: string) {
    return invoke<AiChatSummary>("compress_ai_chat_messages", { sessionId });
}

// --- 全库问答向量索引（RAG） ---

export interface EmbeddingStatus {
    modelDownloaded: boolean;
    runtimeReady: boolean;
    indexing?: boolean;
    indexedItems: number;
    chunkCount: number;
    modelId: string;
    dim: number;
}

export async function getEmbeddingStatus() {
    return invoke<EmbeddingStatus>("get_embedding_status");
}

/** 单篇笔记的向量索引详情。 */
export interface EmbeddingItemDetail {
    item_id: string;
    title: string;
    /** 向量块数；0 = 未索引 */
    chunk_count: number;
    /** 最后一次索引时间；空 = 未索引 */
    last_indexed_at: string;
    /** frontmatter rag:false 被排除出全库问答 */
    rag_disabled: boolean;
}

export interface EmbeddingIndexDetail {
    items: EmbeddingItemDetail[];
    indexed_count: number;
    missing_count: number;
    excluded_count: number;
    total_chunks: number;
}

export async function getEmbeddingIndexDetail() {
    return invoke<EmbeddingIndexDetail>("get_embedding_index_detail");
}

export async function downloadEmbeddingModel(mirror?: string) {
    return invoke<void>("download_embedding_model", { mirror: mirror ?? null });
}

/** 批量索引结果：已索引笔记数、是否被取消、失败（跳过）数。 */
export interface EmbeddingIndexOutcome {
    indexed: number;
    cancelled: boolean;
    /** 索引失败（跳过）的笔记数，失败详情见应用日志 */
    failed?: number;
}

/** 取消正在进行的模型下载（.part 已落盘，重新下载自动续传）。 */
export async function cancelEmbeddingDownload() {
    return invoke<boolean>("cancel_embedding_download");
}

export async function rebuildEmbeddings() {
    return invoke<EmbeddingIndexOutcome>("rebuild_embeddings");
}

export async function reindexItemEmbedding(itemId: string) {
    return invoke<void>("reindex_item_embedding", { itemId });
}

/** 差量补建缺失向量（RAG 开启/模型下载完成后调用；模型未就绪时返回 indexed=0）。 */
export async function ensureEmbeddingIndex() {
    return invoke<EmbeddingIndexOutcome>("ensure_embedding_index");
}

/** 取消正在进行的批量索引。 */
export async function cancelEmbeddingRebuild() {
    return invoke<void>("cancel_embedding_rebuild");
}

/** 从本地目录导入 embedding 模型文件（离线环境使用）。 */
export async function importEmbeddingModelFromDir(sourceDir: string) {
    return invoke<void>("import_embedding_model_from_dir", { sourceDir });
}

export async function sendAiChatMessage(
    sessionId: string,
    title: string,
    content: string,
    question: string,
    onEvent: (event: AiChatStreamEvent) => void,
    options?: {
        model?: string;
        extraNotes?: AiChatExtraNote[];
        useRag?: boolean;
        itemId?: string;
        ragTopK?: number;
        ragMinScore?: number;
    },
) {
    const channel = new Channel<AiChatStreamEvent>();
    channel.onmessage = onEvent;
    return invoke<void>("send_ai_chat_message", {
        sessionId,
        title,
        content,
        question,
        model: options?.model ?? null,
        extraNotes: options?.extraNotes ?? [],
        useRag: options?.useRag ?? false,
        itemId: options?.itemId ?? null,
        ragTopK: options?.ragTopK ?? null,
        ragMinScore: options?.ragMinScore ?? null,
        onEvent: channel,
    });
}

export async function regenerateAiChatReply(
    sessionId: string,
    title: string,
    content: string,
    onEvent: (event: AiChatStreamEvent) => void,
    options?: { model?: string; extraNotes?: AiChatExtraNote[] },
) {
    const channel = new Channel<AiChatStreamEvent>();
    channel.onmessage = onEvent;
    return invoke<void>("regenerate_ai_chat_reply", {
        sessionId,
        title,
        content,
        model: options?.model ?? null,
        extraNotes: options?.extraNotes ?? [],
        onEvent: channel,
    });
}

// Search commands
export type SearchMode = "normal" | "advanced";
export type SearchScope = "content" | "tags" | "attachments" | "versions";

export interface SearchPageOptions {
    tab?: "recent" | "pinned" | "favorite";
    tag?: string;
    sort?: "updated" | "created" | "title";
    mode?: SearchMode;
    scopes?: SearchScope[];
    limit?: number;
    offset?: number;
}

export interface SearchResultDto {
    id: string;
    title: string;
    item_type: string;
    summary: string;
    created_at?: string;
    updated_at?: string;
    pinned?: boolean;
    favorite?: boolean;
    matched_fields?: string[];
    context?: string;
    highlight_terms?: string[];
}

export interface SearchPageDto {
    results: SearchResultDto[];
    total: number;
}

export async function searchItems(
    query: string,
    itemType?: string,
    options: SearchPageOptions = {},
) {
    return invoke<SearchPageDto>("search_items", {
        query,
        itemType: itemType ?? null,
        tab: options.tab ?? null,
        tag: options.tag ?? null,
        sort: options.sort ?? null,
        mode: options.mode ?? "normal",
        scopes: options.scopes ?? ["content"],
        limit: options.limit ?? 50,
        offset: options.offset ?? 0,
    });
}

// Attachment commands
export async function addAttachment(itemId: string, path: string) {
    return invoke<AttachmentResult>("add_attachment", { itemId, path });
}

export async function addAttachmentData(
    itemId: string,
    filename: string,
    mimeType: string,
    data: string,
) {
    return invoke<AttachmentResult>("add_attachment_data", {
        itemId,
        filename,
        mimeType,
        data,
    });
}

export interface ItemPageDto {
    items: ItemDto[];
    total: number;
}

export interface ItemPageOptions {
    itemType?: string;
    tab?: "recent" | "pinned" | "favorite";
    tag?: string;
    sort?: "updated" | "created" | "title";
    limit?: number;
    offset?: number;
}

export async function getItemsPage(options: ItemPageOptions = {}) {
    return invoke<ItemPageDto>("get_items_page", {
        itemType: options.itemType ?? null,
        tab: options.tab ?? "recent",
        tag: options.tag ?? "all",
        sort: options.sort ?? "updated",
        limit: options.limit ?? 50,
        offset: options.offset ?? 0,
    });
}

export async function getAttachments(itemId: string) {
    return invoke("get_attachments", { itemId });
}

export async function getAttachmentItemIds() {
    return invoke<string[]>("get_attachment_item_ids");
}

export async function deleteAttachment(id: string) {
    return invoke("delete_attachment", { id });
}

export async function exportAttachment(sourcePath: string, destinationPath: string) {
    return invoke("export_attachment", { sourcePath, destinationPath });
}

export async function getStorageConsistencyReport() {
    return invoke<StorageConsistencyReport>("get_storage_consistency_report");
}

export async function repairStorageConsistency() {
    return invoke<StorageConsistencyReport>("repair_storage_consistency");
}

// Version commands
export async function getVersions(itemId: string) {
    return invoke("get_versions", { itemId });
}

export async function createVersion(
    itemId: string,
    content: string,
    changeSummary?: string,
    name?: string,
    description?: string,
) {
    return invoke("create_version", {
        itemId,
        content,
        changeSummary: changeSummary ?? null,
        name: name ?? null,
        description: description ?? null,
    });
}

export async function updateVersion(
    id: string,
    name: string,
    description: string,
) {
    return invoke("update_version", { id, name, description });
}

export async function restoreVersion(versionId: string) {
    return invoke("restore_version", { versionId });
}

export async function deleteVersion(versionId: string) {
    return invoke("delete_version", { versionId });
}

// Item DTO
export interface ItemDto {
    id: string;
    title: string;
    item_type: string;
    content: string;
    summary: string;
    summary_mode?: SummaryMode;
    pinned: boolean;
    favorite: boolean;
    encrypted: boolean;
    created_at: string;
    updated_at: string;
}

export interface NoteLinkDto {
    source_id: string;
    source_title: string;
    target_title: string;
    target_id: string | null;
}

export interface NoteLinkGraphNodeDto {
    id: string;
    title: string;
}

export interface NoteLinkGraphEdgeDto {
    source_id: string;
    target_id: string | null;
    target_title: string;
}

export interface NoteLinkGraphDto {
    nodes: NoteLinkGraphNodeDto[];
    edges: NoteLinkGraphEdgeDto[];
}

export async function getNoteLinks(itemId: string) {
    return invoke<NoteLinkDto[]>("get_note_links", { itemId });
}

export async function getNoteBacklinks(itemId: string) {
    return invoke<NoteLinkDto[]>("get_note_backlinks", { itemId });
}

export async function getNoteLinkGraph() {
    return invoke<NoteLinkGraphDto>("get_note_link_graph");
}

export interface TrashItemDto {
    item: ItemDto;
    deleted_at: string;
}

// Tag commands
export interface TagDto {
    name: string;
    color: string;
}

export async function getAllTags() {
    return invoke<TagDto[]>("get_all_tags");
}

export async function createTag(name: string, color: string) {
    return invoke<TagDto>("create_tag", { name, color });
}

export async function deleteTag(name: string) {
    return invoke("delete_tag", { name });
}

export async function getItemTags(itemId: string) {
    return invoke<TagDto[]>("get_item_tags", { itemId });
}

export async function setItemTags(itemId: string, tagNames: string[]) {
    return invoke("set_item_tags", { itemId, tagNames });
}

export async function getAllItemTagMappings() {
    return invoke<[string, string][]>("get_all_item_tag_mappings");
}

export async function renameTag(oldName: string, newName: string) {
    return invoke<TagDto>("rename_tag", { oldName, newName });
}

export async function updateTagColor(name: string, color: string) {
    return invoke<TagDto>("update_tag_color", { name, color });
}

export async function getTagItemCounts() {
    return invoke<[string, string, number][]>("get_tag_item_counts");
}

// DB path command
export async function getDbPath() {
    return invoke<string>("get_db_path");
}

// Autostart commands
export async function setAutostart(enabled: boolean) {
    if (enabled) {
        return invoke("plugin:autostart|enable");
    }
    return invoke("plugin:autostart|disable");
}

export async function getAutostart() {
    return invoke<boolean>("plugin:autostart|is_enabled");
}

// Window behavior sync
export async function updateWindowBehavior(
    minimizeToTray: boolean,
    closeKeepRunning: boolean,
) {
    return invoke("update_window_behavior", {
        minimizeToTray,
        closeKeepRunning,
    });
}

// Library data (combined fetch)
export interface LibraryData {
    items: ItemDto[];
    tags: TagDto[];
    mappings: [string, string][];
}

export async function getLibraryData() {
    return invoke<LibraryData>("get_library_data");
}

// Diagnostics
export interface SqlLogConfig {
    enabled: boolean;
    to_console: boolean;
    to_file: boolean;
    pretty: boolean;
    max_len: number;
}

export async function getSqlLogConfig() {
    return invoke<SqlLogConfig>("get_sql_log_config");
}

export async function updateSqlLogConfig(config: SqlLogConfig) {
    return invoke<SqlLogConfig>("update_sql_log_config", { config });
}

export async function clearSqlLog() {
    return invoke("clear_sql_log");
}

export async function getLogDir() {
    return invoke<string>("get_log_dir");
}

export async function getSqlLogPath() {
    return invoke<string>("get_sql_log_path");
}

// ZIP export/import
export interface ExportOptions {
    includeTags: boolean;
    includeAttachments: boolean;
    includeVersions: boolean;
}

export interface ImportOptions {
    includeTags: boolean;
    includeAttachments: boolean;
    includeVersions: boolean;
    overwrite: boolean;
}

export interface ExportSizeEstimate {
    items_json: number;
    tags_json: number;
    versions_json: number;
    attachments: number;
    total: number;
}

export async function getExportSizeEstimate() {
    return invoke<ExportSizeEstimate>("get_export_size_estimate");
}

export async function exportDataZip(path: string, options: ExportOptions) {
    return invoke("export_data_zip", { path, options: {
        include_tags: options.includeTags,
        include_attachments: options.includeAttachments,
        include_versions: options.includeVersions,
    }});
}

export async function exportDataZipToDefault(options: ExportOptions) {
    return invoke<string>("export_data_zip_to_default", { options: {
        include_tags: options.includeTags,
        include_attachments: options.includeAttachments,
        include_versions: options.includeVersions,
    }});
}

export async function importDataZip(path: string, options: ImportOptions) {
    return invoke("import_data_zip", { path, options: {
        include_tags: options.includeTags,
        include_attachments: options.includeAttachments,
        include_versions: options.includeVersions,
        overwrite: options.overwrite,
    }});
}

export async function importDataZipBytes(data: number[], options: ImportOptions) {
    return invoke("import_data_zip_bytes", { data, options: {
        include_tags: options.includeTags,
        include_attachments: options.includeAttachments,
        include_versions: options.includeVersions,
        overwrite: options.overwrite,
    }});
}

// File save helpers
export async function saveToFile(path: string, content: string) {
    return invoke<void>("save_to_file", { path, content });
}

export async function saveBinaryFile(path: string, bytes: Uint8Array) {
    return invoke<void>("save_binary_file", { path, bytes: Array.from(bytes) });
}

// Markdown ZIP export
export interface MarkdownExportOptions {
    includeFrontmatter: boolean;
    includeAttachments: boolean;
}

export interface MarkdownExportSummary {
    note_count: number;
    attachment_count: number;
}

export async function exportMarkdownZip(path: string, options: MarkdownExportOptions) {
    return invoke<MarkdownExportSummary>("export_markdown_zip", { path, options: {
        include_frontmatter: options.includeFrontmatter,
        include_attachments: options.includeAttachments,
    }});
}

export async function exportMarkdownZipToDefault(options: MarkdownExportOptions) {
    return invoke<string>("export_markdown_zip_to_default", { options: {
        include_frontmatter: options.includeFrontmatter,
        include_attachments: options.includeAttachments,
    }});
}

/** 批量导出所选笔记为 Markdown ZIP（含附件；回收站笔记自动排除）。 */
export async function exportSelectedMarkdownZip(itemIds: string[], path: string, options: MarkdownExportOptions) {
    return invoke<MarkdownExportSummary>("export_selected_markdown_zip", {
        itemIds,
        path,
        options: {
            include_frontmatter: options.includeFrontmatter,
            include_attachments: options.includeAttachments,
        },
    });
}

// Auto backup
export interface RemoteBackupConfig {
    enabled: boolean;
    endpoint: string;
    remote_path: string;
    username: string;
    password_configured: boolean;
    last_upload_at: string | null;
    last_upload_filename: string | null;
    last_upload_error: string | null;
}

export interface AutoBackupConfig {
    enabled: boolean;
    interval_days: number;
    max_backups: number;
    expire_days: number;
    last_backup_at: string | null;
    last_backup_filename?: string | null;
    last_backup_size?: number | null;
    last_backup_error?: string | null;
    remote: RemoteBackupConfig;
}

export interface BackupFileInfo {
    filename: string;
    size: number;
    created_at: string;
    backup_type: "automatic" | "manual";
    verified: boolean;
    verification_error: string | null;
}

export interface BackupVerification {
    filename: string;
    size: number;
    valid: boolean;
    checked_at: string;
    error: string | null;
}

export async function getAutoBackupConfig() {
    return invoke<AutoBackupConfig>("get_auto_backup_config");
}

export function updateAutoBackupConfig(config: AutoBackupConfig) {
    return queueSettingsOperation(() => invoke("update_auto_backup_config", { config }));
}

export function saveRemoteBackupPassword(password: string) {
    return queueSettingsOperation(() => invoke("save_remote_backup_password", { password }));
}

export function clearRemoteBackupPassword() {
    return queueSettingsOperation(() => invoke("clear_remote_backup_password"));
}

export async function testRemoteBackup() {
    return invoke<boolean>("test_remote_backup");
}

export async function triggerBackupNow() {
    return invoke<string>("trigger_backup_now");
}

export async function getBackupDirPath() {
    return invoke<string>("get_backup_dir_path");
}

export async function listBackups() {
    return invoke<BackupFileInfo[]>("list_backups");
}

export async function deleteBackup(filename: string) {
    return invoke("delete_backup", { filename });
}

export async function verifyBackup(filename: string) {
    return invoke<BackupVerification>("verify_backup", { filename });
}

// Settings (SQLite-backed)
// 同一窗口内保持调用顺序，避免后台线程的调度顺序覆盖较新的设置。
let settingsQueue: Promise<void> = Promise.resolve();
function queueSettingsOperation<T>(operation: () => Promise<T>): Promise<T> {
    const result = settingsQueue.then(operation);
    settingsQueue = result.then(() => undefined, () => undefined);
    return result;
}

export function loadAllSettings() {
    return queueSettingsOperation(() => invoke<Record<string, string>>("load_all_settings"));
}

export function saveSettings(settings: Record<string, string>) {
    return queueSettingsOperation(() => invoke("save_settings", { settings }));
}

// Sync types
export interface SyncConfig {
    enabled: boolean;
    /** 同步后端："http"（自建服务器）或 "webdav"（WebDAV 真同步）。 */
    backend?: string;
    server_url: string;
    /** Token 仅由 Rust 后端保存在系统凭据库，前端不会收到真实值。 */
    access_token?: string;
    refresh_token?: string;
    user_id: string;
    authenticated: boolean;
    device_id: string;
    auto_sync: boolean;
    sync_interval_minutes: number;
    conflict_resolution: string;
    sync_attachments: boolean;
    last_sync_at: string | null;
    last_snapshot_id: string | null;
}

// WebDAV 真同步配置（地址/账号存 SQLite，密码存系统凭据库）
export interface WebdavSyncConfig {
    endpoint: string;
    username: string;
    remote_dir: string;
    password_configured: boolean;
    /** 自签 HTTPS 证书：跳过 TLS 校验（仅建议私有网络使用） */
    accept_invalid_certs?: boolean;
}

export async function getWebdavSyncConfig() {
    return invoke<WebdavSyncConfig>("get_webdav_sync_config");
}

export async function updateWebdavSyncConfig(config: WebdavSyncConfig) {
    return invoke<WebdavSyncConfig>("update_webdav_sync_config", { config });
}

export async function saveWebdavSyncPassword(password: string) {
    return invoke<void>("save_webdav_sync_password", { password });
}

export async function clearWebdavSyncPassword() {
    return invoke<void>("clear_webdav_sync_password");
}

export async function testWebdavSyncConnection() {
    return invoke<boolean>("test_webdav_sync_connection");
}

/** WebDAV 远端快照历史条目（简化版）。 */
export interface WebdavSnapshotEntry {
    snapshot_id: string;
    created_at: string;
}

export async function getWebdavSyncSnapshots() {
    return invoke<WebdavSnapshotEntry[]>("get_webdav_sync_snapshots");
}

export interface SyncState {
    status: string;
    progress: { phase: string; current: number; total: number } | null;
    last_error: string | null;
    last_sync_at: string | null;
    queued: boolean;
    retry_count: number;
    next_retry_at: string | null;
    paused: boolean;
}

export interface SyncQueueStatus {
    queued: boolean;
    retry_count: number;
    next_retry_at: string | null;
    last_error: string | null;
    paused: boolean;
}

export interface ConflictInfo {
    record_id: string;
    table_name: string;
    local_data: Record<string, unknown>;
    remote_data: Record<string, unknown>;
    local_updated_at: string;
    remote_updated_at: string;
    content_hash: string;
    remote_content_hash: string;
}

export interface ConflictResolutionChoice {
    table_name: string;
    record_id: string;
    choice: "local" | "remote" | "merged";
    merged_data?: Record<string, unknown>;
}

export interface SyncResult {
    pushed: number;
    pulled: number;
    skipped: number;
    conflicts: number;
    pending_conflicts: ConflictInfo[] | null;
    attachments_uploaded: number;
    attachments_downloaded: number;
    snapshot_id: string;
}

export interface SyncLoginResult {
    user_id: string;
    email: string;
    access_token?: string;
    refresh_token?: string;
}

export interface SyncHistoryEntry {
    snapshot_id: string;
    record_count: number;
    total_size: number;
    created_at: string;
}

export interface PaginatedSyncHistory {
    items: SyncHistoryEntry[];
    total: number;
    page: number;
    page_size: number;
}

export interface SyncDevice {
    device_id: string;
    created_at: string;
    last_seen_at: string;
    expires_at: string;
    is_current: boolean;
}

// Sync commands
export async function getSyncConfig() {
    return invoke<SyncConfig>("get_sync_config");
}

export async function saveSyncConfig(config: SyncConfig) {
    return invoke("save_sync_config_cmd", { config });
}

export async function getSyncState() {
    return invoke<SyncState>("get_sync_state");
}

export async function getSyncQueueStatus() {
    return invoke<SyncQueueStatus>("get_sync_queue_status");
}

export async function triggerSync() {
    return invoke<SyncResult>("trigger_sync");
}

export async function pauseSync() {
    return invoke<SyncQueueStatus>("pause_sync");
}

export async function resumeSync() {
    return invoke<SyncQueueStatus>("resume_sync");
}

export async function syncLogin(
    serverUrl: string,
    email: string,
    password: string,
) {
    return invoke<SyncLoginResult>("sync_login", { serverUrl, email, password });
}

export async function syncRegister(
    serverUrl: string,
    email: string,
    password: string,
    verifyCode?: string,
) {
    return invoke<SyncLoginResult>("sync_register", { serverUrl, email, password, verifyCode: verifyCode ?? null });
}

export async function syncLogout() {
    return invoke("sync_logout");
}

export async function syncForgotPassword(
    serverUrl: string,
    email: string,
    lang: string = "zh-CN",
): Promise<string | null> {
    return invoke<string | null>("sync_forgot_password", { serverUrl, email, lang });
}

export async function syncResetPassword(
    serverUrl: string,
    email: string,
    resetToken: string,
    newPassword: string,
) {
    return invoke("sync_reset_password", {
        serverUrl,
        email,
        resetToken,
        newPassword,
    });
}

export async function testSyncConnection(serverUrl: string) {
    return invoke<boolean>("test_sync_connection", { serverUrl });
}

export async function getSyncHistory(page: number = 1, pageSize: number = 10) {
    return invoke<PaginatedSyncHistory>("get_sync_history", { page, pageSize });
}

export async function getSyncDevices() {
    return invoke<SyncDevice[]>("get_sync_devices");
}

export async function revokeSyncDevice(deviceId: string) {
    return invoke<void>("revoke_sync_device", { deviceId });
}

export async function getPendingConflicts() {
    return invoke<ConflictInfo[] | null>("get_pending_conflicts");
}

export async function resolveSyncConflicts(
    resolutions: ConflictResolutionChoice[],
) {
    return invoke<SyncResult>("resolve_sync_conflicts", { resolutions });
}

export async function cancelSyncConflicts() {
    return invoke("cancel_sync_conflicts");
}

// ── User Profile ──────────────────────────────────────────────

export interface UserProfile {
    id: string;
    email: string;
    nickname: string | null;
    avatar_url: string | null;
    bio: string | null;
    phone: string | null;
    address: string | null;
    created_at: string | null;
}

export async function getUserProfile(): Promise<UserProfile> {
    return invoke<UserProfile>("get_user_profile");
}

export async function updateUserProfile(updates: {
    nickname?: string;
    bio?: string;
    phone?: string;
    address?: string;
}): Promise<UserProfile> {
    return invoke<UserProfile>("update_user_profile", { updates });
}

export async function changePassword(oldPassword: string, newPassword: string): Promise<void> {
    return invoke("change_password", { payload: { old_password: oldPassword, new_password: newPassword } });
}

export async function uploadAvatar(filePath: string): Promise<UserProfile> {
    return invoke<UserProfile>("upload_avatar", { filePath });
}

export async function deleteAccount(): Promise<void> {
    return invoke("delete_account");
}

export async function sendVerifyCode(serverUrl: string, email: string, lang: string = "zh-CN"): Promise<void> {
    return invoke("send_verify_code", { serverUrl, email, lang });
}
