import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Database, Download, FolderUp, Loader2, RefreshCw, XCircle } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
    cancelEmbeddingRebuild,
    downloadEmbeddingModel,
    ensureEmbeddingIndex,
    getEmbeddingStatus,
    importEmbeddingModelFromDir,
    rebuildEmbeddings,
    type EmbeddingStatus,
} from "../../../services/tauriCommands";
import { useSettingsStore } from "../../../stores/settingsStore";
import { useToastStore } from "../../../stores/toastStore";
import { SettingsGroup, SettingsRow, SettingsToggle, SecondaryButton, inputClass } from "../ui";

interface EmbeddingProgress {
    phase: "downloading" | "indexing" | "done";
    filename: string;
    current: number;
    total: number;
    cancelled?: boolean;
}

/** 全库问答（RAG）设置组：开关、检索参数、本地向量模型下载、索引重建。 */
export function EmbeddingSettingsGroup() {
    const { t } = useTranslation(["settings", "common"]);
    const aiRagEnabled = useSettingsStore((s) => s.settings.aiRagEnabled);
    const aiRagTopK = useSettingsStore((s) => s.settings.aiRagTopK);
    const aiRagMinScore = useSettingsStore((s) => s.settings.aiRagMinScore);
    const updateSetting = useSettingsStore((s) => s.updateSetting);
    const [status, setStatus] = useState<EmbeddingStatus | null>(null);
    const [mirror, setMirror] = useState("");
    const [downloading, setDownloading] = useState(false);
    const [rebuilding, setRebuilding] = useState(false);
    const [progress, setProgress] = useState<EmbeddingProgress | null>(null);

    async function refreshStatus() {
        try {
            setStatus(await getEmbeddingStatus());
        } catch {
            setStatus(null);
        }
    }

    useEffect(() => {
        void refreshStatus();
        const unlisten = listen<EmbeddingProgress>("quantanote-embedding-progress", (event) => {
            setProgress(event.payload);
            if (event.payload.phase === "done") {
                void refreshStatus();
            }
        });
        return () => {
            void unlisten.then((fn) => fn());
        };
    }, []);

    async function handleDownload() {
        if (downloading) return;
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
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            setDownloading(false);
            setProgress(null);
            void refreshStatus();
        }
    }

    /** 离线环境：从本地目录导入模型文件（model.safetensors / tokenizer.json / config.json）。 */
    async function handleImport() {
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
            void refreshStatus();
        }
    }

    async function handleRebuild() {
        if (rebuilding) return;
        if (!window.confirm(t("settings:ai.embeddingRebuildConfirm"))) return;
        setRebuilding(true);
        try {
            const outcome = await rebuildEmbeddings();
            if (outcome.cancelled) {
                useToastStore.getState().addToast("info", t("settings:ai.embeddingCancelled", { count: outcome.indexed }));
            } else {
                useToastStore.getState().addToast("success", t("settings:ai.embeddingRebuilt", { count: outcome.indexed }));
            }
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            setRebuilding(false);
            setProgress(null);
            void refreshStatus();
        }
    }

    function handleCancelRebuild() {
        void cancelEmbeddingRebuild();
    }

    const busyText = progress
        ? progress.phase === "downloading"
            ? `${progress.filename || "..."} ${progress.total > 0 ? `${Math.round((progress.current / progress.total) * 100)}%` : ""}`
            : progress.phase === "indexing"
              ? `${progress.current}/${progress.total}`
              : ""
        : "";

    return (
        <SettingsGroup title={t("settings:ai.embeddingGroup")} testId="ai-embedding-settings">
            <SettingsRow label={t("settings:ai.ragToggle")} desc={t("settings:ai.ragToggleDesc")}>
                <SettingsToggle
                    value={aiRagEnabled}
                    onChange={(value) => updateSetting("aiRagEnabled", value)}
                    testId="ai-rag-toggle"
                />
            </SettingsRow>
            <SettingsRow label={t("settings:ai.embeddingModel")} desc={status ? `${status.modelId} · ${t("settings:ai.embeddingIndexed", { count: status.indexedItems })}` : undefined}>
                <span className="text-xs text-[var(--muted)]" data-testid="embedding-status-text">
                    {status ? (status.modelDownloaded ? t("settings:ai.embeddingDownloaded") : t("settings:ai.embeddingNotDownloaded")) : t("common:buttons.loading")}
                </span>
                {status && !status.modelDownloaded && !downloading && (
                    <SecondaryButton data-testid="embedding-download-btn" onClick={() => { void handleDownload(); }}>
                        {downloading ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Download className="h-3.5 w-3.5" />}
                        {t("settings:ai.embeddingDownloadBtn")}
                    </SecondaryButton>
                )}
                {status && !status.modelDownloaded && !downloading && (
                    <SecondaryButton
                        data-testid="embedding-import-btn"
                        title={t("settings:ai.embeddingImportDesc")}
                        onClick={() => { void handleImport(); }}
                    >
                        <FolderUp className="h-3.5 w-3.5" />
                        {t("settings:ai.embeddingImportBtn")}
                    </SecondaryButton>
                )}
                {status?.modelDownloaded && !rebuilding && (
                    <SecondaryButton data-testid="embedding-rebuild-btn" onClick={() => { void handleRebuild(); }}>
                        <RefreshCw className="h-3.5 w-3.5" />
                        {t("settings:ai.embeddingRebuildBtn")}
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
                        updateSetting("aiRagMinScore", Math.min(0.99, Math.max(0, Number.isFinite(parsed) ? parsed : 0)));
                    }}
                />
            </SettingsRow>
            {(downloading || rebuilding) && busyText && (
                <div className="mx-4 my-2 flex items-center gap-2 rounded-xl bg-[var(--field)] px-3 py-2 text-xs text-[var(--muted)]" data-testid="embedding-progress">
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    <Database className="h-3.5 w-3.5" />
                    <span className="flex-1">{busyText}</span>
                    {rebuilding && progress?.phase === "indexing" && (
                        <SecondaryButton data-testid="embedding-cancel-btn" onClick={handleCancelRebuild}>
                            <XCircle className="h-3.5 w-3.5" />
                            {t("settings:ai.embeddingCancelBtn")}
                        </SecondaryButton>
                    )}
                </div>
            )}
        </SettingsGroup>
    );
}
