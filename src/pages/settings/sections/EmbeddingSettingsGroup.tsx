import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Database, Download, Loader2, RefreshCw } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import {
    downloadEmbeddingModel,
    getEmbeddingStatus,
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
}

/** 全库问答（RAG）设置组：开关、本地向量模型下载、索引重建。 */
export function EmbeddingSettingsGroup() {
    const { t } = useTranslation(["settings", "common"]);
    const aiRagEnabled = useSettingsStore((s) => s.settings.aiRagEnabled);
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
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            setDownloading(false);
            setProgress(null);
            void refreshStatus();
        }
    }

    async function handleRebuild() {
        if (rebuilding) return;
        if (!window.confirm(t("settings:ai.embeddingRebuildConfirm"))) return;
        setRebuilding(true);
        try {
            const indexed = await rebuildEmbeddings();
            useToastStore.getState().addToast("success", t("settings:ai.embeddingRebuilt", { count: indexed }));
        } catch (error) {
            useToastStore.getState().addToast("error", String(error).replace(/^Error:?\s*/i, ""));
        } finally {
            setRebuilding(false);
            setProgress(null);
            void refreshStatus();
        }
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
            {(downloading || rebuilding) && busyText && (
                <div className="mx-4 my-2 flex items-center gap-2 rounded-xl bg-[var(--field)] px-3 py-2 text-xs text-[var(--muted)]" data-testid="embedding-progress">
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    <Database className="h-3.5 w-3.5" />
                    {busyText}
                </div>
            )}
        </SettingsGroup>
    );
}
