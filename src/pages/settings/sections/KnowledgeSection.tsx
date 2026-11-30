import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Brain, Download, FolderUp, Loader2, RefreshCw, XCircle } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Modal } from "../../../components/common/Modal";
import {
    cancelEmbeddingDownload,
    cancelEmbeddingRebuild,
    downloadEmbeddingModel,
    ensureEmbeddingIndex,
    getEmbeddingIndexDetail,
    getEmbeddingStatus,
    importEmbeddingModelFromDir,
    rebuildEmbeddings,
    reindexItemEmbedding,
    type EmbeddingIndexDetail,
    type EmbeddingItemDetail,
    type EmbeddingStatus,
} from "../../../services/tauriCommands";
import { useAppStore } from "../../../stores/appStore";
import { DEFAULT_AI_RAG_MIN_SCORE, useSettingsStore } from "../../../stores/settingsStore";
import { useToastStore } from "../../../stores/toastStore";
import { SettingsGroup, SettingsHeader, SettingsRow, SettingsToggle, SecondaryButton, inputClass } from "../ui";

interface EmbeddingProgress {
    phase: "downloading" | "indexing" | "done";
    filename: string;
    current: number;
    total: number;
    cancelled?: boolean;
}

/** 知识库分区：全库问答（RAG）的全部配置与索引管理集中于此。 */
export function KnowledgeSection() {
    const { t } = useTranslation(["settings", "common"]);
    const aiRagEnabled = useSettingsStore((s) => s.settings.aiRagEnabled);
    const aiRagTopK = useSettingsStore((s) => s.settings.aiRagTopK);
    const aiRagMinScore = useSettingsStore((s) => s.settings.aiRagMinScore);
    const updateSetting = useSettingsStore((s) => s.updateSetting);
    const [status, setStatus] = useState<EmbeddingStatus | null>(null);
    const [detail, setDetail] = useState<EmbeddingIndexDetail | null>(null);
    const [detailOpen, setDetailOpen] = useState(false);
    const [mirror, setMirror] = useState("");
    const [downloading, setDownloading] = useState(false);
    const [rebuilding, setRebuilding] = useState(false);
    const [backfillingId, setBackfillingId] = useState<string | null>(null);
    const [itemError, setItemError] = useState<{ id: string; message: string } | null>(null);
    const [progress, setProgress] = useState<EmbeddingProgress | null>(null);
    const [statusError, setStatusError] = useState(false);
    const [detailError, setDetailError] = useState(false);
    const [importing, setImporting] = useState(false);
    const [visibleCount, setVisibleCount] = useState(100);
    const mounted = useRef(false);
    const statusRequest = useRef(0);
    const detailRequest = useRef(0);
    const operation = useRef(false);

    async function refreshStatus() {
        const request = ++statusRequest.current;
        try {
            const result = await getEmbeddingStatus();
            if (mounted.current && request === statusRequest.current) {
                setStatus(result);
                setStatusError(false);
                if (!result.indexing) setProgress((value) => value?.phase === "indexing" ? null : value);
            }
        } catch {
            if (mounted.current && request === statusRequest.current) { setStatus(null); setStatusError(true); }
        }
    }

    async function refreshDetail() {
        const request = ++detailRequest.current;
        try {
            const result = await getEmbeddingIndexDetail();
            if (mounted.current && request === detailRequest.current) { setDetail(result); setDetailError(false); }
        } catch {
            if (mounted.current && request === detailRequest.current) { setDetail(null); setDetailError(true); }
        }
    }

    useEffect(() => {
        mounted.current = true;
        void refreshStatus();
        void refreshDetail();
        const unlisten = listen<EmbeddingProgress>("quantanote-embedding-progress", (event) => {
            setProgress(event.payload);
            if (event.payload.phase === "done") {
                void refreshStatus();
                void refreshDetail();
            }
        });
        return () => {
            mounted.current = false;
            statusRequest.current++;
            detailRequest.current++;
            void unlisten.then((fn) => fn()).catch(() => {});
        };
    }, []);

    useEffect(() => {
        if (!status?.indexing && progress?.phase !== "indexing") return;
        const timer = window.setInterval(() => { void refreshStatus(); }, 2000);
        return () => window.clearInterval(timer);
    }, [status?.indexing, progress?.phase]);

    function openNote(noteId: string) {
        const app = useAppStore.getState();
        app.selectItem(noteId);
        app.navigate("document");
    }

    async function handleDownload() {
        if (operation.current) return;
        operation.current = true;
        setDownloading(true);
        try {
            await downloadEmbeddingModel(mirror.trim() || undefined);
            useToastStore.getState().addToast("success", t("settings:ai.embeddingDownloaded"));
            // 下载完成后补齐此前缺失的向量（仅当 RAG 已开启；模型未就绪时后端静默跳过）
            if (useSettingsStore.getState().settings.aiRagEnabled) {
                const outcome = await ensureEmbeddingIndex();
                if (outcome.indexed > 0 && !outcome.cancelled) {
                    useToastStore
                        .getState()
                        .addToast("success", t("settings:ai.embeddingBackfilled", { count: outcome.indexed }));
                }
            }
        } catch (error) {
            const message = String(error).replace(/^Error:?\s*/i, "");
            // 用户主动取消：提示已保留进度而非报错
            if (message.includes("已取消")) {
                useToastStore.getState().addToast("info", t("settings:ai.embeddingDownloadCancelled"));
            } else {
                useToastStore.getState().addToast("error", message);
            }
        } finally {
            operation.current = false;
            setDownloading(false);
            setProgress(null);
            void refreshStatus();
            void refreshDetail();
        }
    }

    function handleCancelDownload() {
        void cancelEmbeddingDownload();
    }

    /** 离线环境：从本地目录导入模型文件（model.safetensors / tokenizer.json / config.json）。 */
    async function handleImport() {
        if (operation.current) return;
        operation.current = true;
        setImporting(true);
        try {
            const selected = await openDialog({ directory: true, multiple: false });
            if (!selected || typeof selected !== "string") return;
            await importEmbeddingModelFromDir(selected);
            useToastStore.getState().addToast("success", t("settings:ai.embeddingImported"));
            // 导入后若 RAG 已开启，自动补齐缺失向量
            if (useSettingsStore.getState().settings.aiRagEnabled) {
                const outcome = await ensureEmbeddingIndex();
                if (outcome.indexed > 0 && !outcome.cancelled) {
                    useToastStore
                        .getState()
                        .addToast("success", t("settings:ai.embeddingBackfilled", { count: outcome.indexed }));
                }
            }
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            operation.current = false;
            setImporting(false);
            void refreshStatus();
            void refreshDetail();
        }
    }

    async function handleRebuild() {
        if (operation.current) return;
        if (!window.confirm(t("settings:ai.embeddingRebuildConfirm"))) return;
        operation.current = true;
        setRebuilding(true);
        try {
            const outcome = await rebuildEmbeddings();
            const failedNote = outcome.failed
                ? t("settings:ai.embeddingFailedNotes", { count: outcome.failed })
                : "";
            if (outcome.cancelled) {
                useToastStore.getState().addToast(
                    "info",
                    t("settings:ai.embeddingCancelled", { count: outcome.indexed }) + failedNote,
                );
            } else {
                useToastStore
                    .getState()
                    .addToast("success", t("settings:ai.embeddingRebuilt", { count: outcome.indexed }) + failedNote);
            }
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            operation.current = false;
            setRebuilding(false);
            setProgress(null);
            void refreshStatus();
            void refreshDetail();
        }
    }

    function handleCancelRebuild() {
        void cancelEmbeddingRebuild();
    }

    async function handleBackfillAll() {
        if (operation.current) return;
        operation.current = true;
        setRebuilding(true);
        try {
            const outcome = await ensureEmbeddingIndex();
            const failed = outcome.failed ? t("settings:ai.embeddingFailedNotes", { count: outcome.failed }) : "";
            useToastStore.getState().addToast(outcome.cancelled ? "info" : "success",
                t(outcome.cancelled ? "settings:ai.embeddingCancelled" : "settings:ai.embeddingBackfilled", { count: outcome.indexed }) + failed);
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            operation.current = false;
            setRebuilding(false);
            setProgress(null);
            void refreshStatus();
            void refreshDetail();
        }
    }

    /** 单篇补建：仅对未索引且未排除的笔记可见。 */
    async function handleBackfillOne(item: EmbeddingItemDetail) {
        if (operation.current) return;
        operation.current = true;
        setBackfillingId(item.item_id);
        setItemError(null);
        try {
            await reindexItemEmbedding(item.item_id);
            useToastStore.getState().addToast("success", t("settings:ai.embeddingItemBackfilled", { title: item.title }));
        } catch (error) {
            const message = String(error).replace(/^Error:?\s*/i, "");
            setItemError({ id: item.item_id, message });
            useToastStore.getState().addToast("error", message);
        } finally {
            operation.current = false;
            setBackfillingId(null);
            void refreshDetail();
        }
    }

    const busyText = progress
        ? progress.phase === "downloading"
            ? `${progress.filename || "..."} ${progress.total > 0 ? `${Math.round((progress.current / progress.total) * 100)}%` : ""}`
            : progress.phase === "indexing"
              ? `${progress.current}/${progress.total}${progress.filename ? ` · ${t("settings:knowledge.currentNoteChunks", { count: progress.filename })}` : ""}`
              : ""
        : "";

    const missingItems = detail?.items.filter((item) => !item.rag_disabled && item.chunk_count === 0) ?? [];
    const indexedItems = detail?.items.filter((item) => !item.rag_disabled && item.chunk_count > 0) ?? [];
    const visibleItems = [...missingItems, ...indexedItems].slice(0, visibleCount);
    const busy = downloading || importing || rebuilding || !!backfillingId || !!status?.indexing || (progress !== null && progress.phase !== "done");

    return (
        <>
            <SettingsHeader
                icon={<Brain className="h-4.5 w-4.5" />}
                title={t("settings:menu.knowledge")}
                description={t("settings:knowledge.description")}
            />

            {/* 检索参数 */}
            <SettingsGroup title={t("settings:knowledge.ragGroup")} testId="knowledge-rag-settings">
                <SettingsRow label={t("settings:ai.ragToggle")} desc={t("settings:ai.ragToggleDesc")}>
                    <SettingsToggle
                        value={aiRagEnabled}
                        onChange={(value) => updateSetting("aiRagEnabled", value)}
                        testId="ai-rag-toggle"
                    />
                </SettingsRow>
                <SettingsRow label={t("settings:ai.embeddingTopK")} desc={t("settings:ai.embeddingTopKDesc")}>
                    <input
                        data-testid="embedding-topk-input"
                        type="number"
                        min={1}
                        max={20}
                        step={1}
                        className={`${inputClass} w-20 text-right`}
                        value={aiRagTopK}
                        onChange={(e) => {
                            const parsed = Number.parseInt(e.currentTarget.value, 10);
                            if (Number.isFinite(parsed)) updateSetting("aiRagTopK", parsed);
                        }}
                        onBlur={(e) => {
                            // 失焦时归一化到 1-20（与后端 clamp 一致）
                            const parsed = Number.parseInt(e.currentTarget.value, 10);
                            updateSetting("aiRagTopK", Math.min(20, Math.max(1, Number.isFinite(parsed) ? parsed : 5)));
                        }}
                    />
                </SettingsRow>
                <SettingsRow label={t("settings:ai.embeddingMinScore")} desc={t("settings:ai.embeddingMinScoreDesc")}>
                    <input
                        data-testid="embedding-minscore-input"
                        type="number"
                        min={0}
                        max={0.99}
                        step={0.05}
                        className={`${inputClass} w-20 text-right`}
                        value={aiRagMinScore}
                        onChange={(e) => {
                            const parsed = Number.parseFloat(e.currentTarget.value);
                            if (Number.isFinite(parsed)) updateSetting("aiRagMinScore", parsed);
                        }}
                        onBlur={(e) => {
                            // 失焦时归一化到 0-0.99（与后端 clamp 一致）
                            const parsed = Number.parseFloat(e.currentTarget.value);
                            updateSetting("aiRagMinScore", Math.min(0.99, Math.max(0, Number.isFinite(parsed) ? parsed : DEFAULT_AI_RAG_MIN_SCORE)));
                        }}
                    />
                </SettingsRow>
            </SettingsGroup>

            {/* 本地向量模型 */}
            <SettingsGroup title={t("settings:knowledge.modelGroup")} testId="knowledge-model-settings">
                <SettingsRow label={t("settings:ai.embeddingModel")} desc={status ? `${status.modelId} · ${status.dim} 维` : undefined}>
                    <span className="text-xs text-[var(--muted)]" data-testid="embedding-status-text">
                        {status
                            ? status.modelDownloaded
                                ? t("settings:ai.embeddingDownloaded")
                                : t("settings:ai.embeddingNotDownloaded")
                            : statusError ? t("settings:knowledge.loadError") : t("common:buttons.loading")}
                    </span>
                    {statusError && <SecondaryButton onClick={() => { setStatusError(false); void refreshStatus(); }}>{t("common:buttons.retry")}</SecondaryButton>}
                    {status && !status.modelDownloaded && !busy && (
                        <SecondaryButton data-testid="embedding-download-btn" onClick={() => { void handleDownload(); }}>
                            <Download className="h-3.5 w-3.5" />
                            {t("settings:ai.embeddingDownloadBtn")}
                        </SecondaryButton>
                    )}
                    {status && !status.modelDownloaded && !busy && (
                        <SecondaryButton
                            data-testid="embedding-import-btn"
                            title={t("settings:ai.embeddingImportDesc")}
                            onClick={() => { void handleImport(); }}
                        >
                            <FolderUp className="h-3.5 w-3.5" />
                            {t("settings:ai.embeddingImportBtn")}
                        </SecondaryButton>
                    )}
                </SettingsRow>
                {status && !status.modelDownloaded && (
                    <SettingsRow label={t("settings:ai.embeddingMirror")} desc={t("settings:ai.embeddingMirrorDesc")}>
                        <input
                            data-testid="embedding-mirror-input"
                            type="url"
                            className={inputClass}
                            value={mirror}
                            placeholder="https://hf-mirror.com"
                            onChange={(e) => setMirror(e.currentTarget.value)}
                        />
                    </SettingsRow>
                )}
                {(downloading || progress?.phase === "downloading") && busyText && (
                    <div className="mx-4 my-2 flex items-center gap-2 rounded-xl bg-[var(--field)] px-3 py-2 text-xs text-[var(--muted)]" data-testid="embedding-download-progress">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        <span className="flex-1">{busyText}</span>
                        <SecondaryButton data-testid="embedding-cancel-download-btn" onClick={handleCancelDownload}>
                            <XCircle className="h-3.5 w-3.5" />
                            {t("settings:ai.embeddingCancelBtn")}
                        </SecondaryButton>
                    </div>
                )}
            </SettingsGroup>

            {/* 向量索引管理 */}
            <SettingsGroup title={t("settings:knowledge.indexGroup")} testId="knowledge-index-settings">
                <SettingsRow label={t("settings:knowledge.indexStats")}>
                    <span className="text-xs text-[var(--muted)]" data-testid="embedding-index-stats">
                        {detail
                            ? t("settings:knowledge.indexStatsValue", {
                                  indexed: detail.indexed_count,
                                  missing: detail.missing_count,
                                  excluded: detail.excluded_count,
                                  chunks: detail.total_chunks,
                              })
                            : detailError ? t("settings:knowledge.loadError") : t("common:buttons.loading")}
                    </span>
                    {detailError && <SecondaryButton onClick={() => { setDetailError(false); void refreshDetail(); }}>{t("common:buttons.retry")}</SecondaryButton>}
                    <SecondaryButton data-testid="embedding-index-list-toggle" onClick={() => setDetailOpen(true)}>
                        {t("settings:knowledge.indexDetails")}
                    </SecondaryButton>
                </SettingsRow>
            </SettingsGroup>

            <Modal open={detailOpen} onClose={() => setDetailOpen(false)} title={t("settings:knowledge.indexDetails")} maxWidth="max-w-2xl">
                <div data-testid="embedding-index-modal" className="space-y-4">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                        <p className="text-sm text-[var(--muted)]">
                            {detail ? t("settings:knowledge.indexStatsValue", {
                                indexed: detail.indexed_count,
                                missing: detail.missing_count,
                                excluded: detail.excluded_count,
                                chunks: detail.total_chunks,
                            }) : detailError ? t("settings:knowledge.loadError") : t("common:buttons.loading")}
                        </p>
                        <div className="flex flex-wrap gap-2">
                            {detailError && <SecondaryButton onClick={() => { setDetailError(false); void refreshDetail(); }}>{t("common:buttons.retry")}</SecondaryButton>}
                            {status?.modelDownloaded && !busy && (
                                <SecondaryButton data-testid="embedding-rebuild-btn" onClick={() => { void handleRebuild(); }}>
                                    <RefreshCw className="h-3.5 w-3.5" />
                                    {t("settings:ai.embeddingRebuildBtn")}
                                </SecondaryButton>
                            )}
                            {status?.modelDownloaded && !busy && detail && detail.missing_count > 0 && (
                                <SecondaryButton data-testid="embedding-backfill-btn" onClick={() => { void handleBackfillAll(); }}>
                                    {t("settings:knowledge.backfillMissing")}
                                </SecondaryButton>
                            )}
                        </div>
                    </div>
                    {(rebuilding || status?.indexing || progress?.phase === "indexing") && (
                        <div className="flex items-center gap-2 rounded-xl bg-[var(--field)] px-3 py-2 text-xs text-[var(--muted)]" data-testid="embedding-progress">
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            <span className="flex-1">{busyText}</span>
                            <SecondaryButton data-testid="embedding-cancel-btn" onClick={handleCancelRebuild}>
                                <XCircle className="h-3.5 w-3.5" />
                                {t("settings:ai.embeddingCancelBtn")}
                            </SecondaryButton>
                        </div>
                    )}
                    {/* 索引详情列表：未索引在上、已索引在下，title 可点击跳转笔记 */}
                    <div className="overflow-hidden rounded-xl border border-[var(--line)]" data-testid="embedding-index-list">
                        <div className="px-3 py-2 text-xs font-medium text-[var(--text)]">
                            {detail ? t("settings:knowledge.indexListTitle", { count: detail.items.length }) : t("settings:knowledge.indexDetails")}
                        </div>
                        {detail && (
                            <div className="max-h-72 overflow-y-auto border-t border-[var(--line)]">
                                {detail.items.length === 0 && (
                                    <p className="px-3 py-3 text-xs text-[var(--muted)]">{t("settings:knowledge.indexListEmpty")}</p>
                                )}
                                {visibleItems.filter((item) => item.chunk_count === 0).map((item) => (
                                    <div key={item.item_id} className="flex items-center justify-between gap-2 border-b border-[var(--line)] px-3 py-2 last:border-b-0" data-testid="embedding-index-item-missing">
                                        <button
                                            className="min-w-0 flex-1 truncate text-left text-xs text-[var(--text)] hover:text-[var(--accent)]"
                                            type="button"
                                            title={item.title}
                                            onClick={() => openNote(item.item_id)}
                                        >
                                            {item.title}
                                        </button>
                                        <span className="shrink-0 text-[10px] text-amber-400">{t("settings:knowledge.notIndexed")}</span>
                                        {itemError?.id === item.item_id && <span role="alert" className="min-w-0 break-words text-xs text-red-400">{itemError.message}</span>}
                                        {status?.modelDownloaded && (
                                            <SecondaryButton
                                                data-testid={`embedding-backfill-${item.item_id}`}
                                                disabled={busy}
                                                onClick={() => { void handleBackfillOne(item); }}
                                            >
                                                {backfillingId === item.item_id ? <Loader2 className="h-3 w-3 animate-spin" /> : t("settings:knowledge.backfillOne")}
                                            </SecondaryButton>
                                        )}
                                    </div>
                                ))}
                                {visibleItems.filter((item) => item.chunk_count > 0).map((item) => (
                                    <div key={item.item_id} className="flex items-center justify-between gap-2 border-b border-[var(--line)] px-3 py-2 last:border-b-0" data-testid="embedding-index-item">
                                        <button
                                            className="min-w-0 flex-1 truncate text-left text-xs text-[var(--text)] hover:text-[var(--accent)]"
                                            type="button"
                                            title={item.title}
                                            onClick={() => openNote(item.item_id)}
                                        >
                                            {item.title}
                                        </button>
                                        <span className="shrink-0 text-[10px] text-[var(--muted)]">
                                            {t("settings:knowledge.chunkCount", { count: item.chunk_count })}
                                            {item.last_indexed_at && ` · ${new Date(item.last_indexed_at).toLocaleDateString()}`}
                                        </span>
                                    </div>
                                ))}
                                {visibleCount < missingItems.length + indexedItems.length && (
                                    <SecondaryButton onClick={() => setVisibleCount((count) => count + 100)}>{t("settings:knowledge.showMore")}</SecondaryButton>
                                )}
                            </div>
                        )}
                    </div>
                    <div className="text-xs text-[var(--muted)]">
                        <span className="font-medium text-[var(--text)]">{t("settings:knowledge.excludedHint")} </span>
                        <span data-testid="knowledge-excluded-count">
                            {detail ? t("settings:knowledge.excludedCount", { count: detail.excluded_count }) : "—"}
                        </span>
                        <p className="mt-1">{t("settings:knowledge.excludedHintDesc")}</p>
                    </div>
                </div>
            </Modal>
        </>
    );
}
