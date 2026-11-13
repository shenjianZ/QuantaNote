import { useEffect, useState } from "react";
import { Download } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Modal } from "./Modal";
import { useSettingsStore } from "../../stores/settingsStore";
import type { MarkdownExportOptions } from "../../services/tauriCommands";

interface MarkdownExportModalProps {
    open: boolean;
    onClose: () => void;
}

export function MarkdownExportModal({ open, onClose }: MarkdownExportModalProps) {
    const { t } = useTranslation(["modals", "common"]);
    const exportMarkdownZipWithOptions = useSettingsStore((s) => s.exportMarkdownZipWithOptions);

    const [options, setOptions] = useState<MarkdownExportOptions>({
        includeFrontmatter: true,
        includeAttachments: true,
    });
    const [busy, setBusy] = useState(false);

    useEffect(() => {
        if (open) {
            setOptions({ includeFrontmatter: true, includeAttachments: true });
        }
    }, [open]);

    async function handleExport() {
        setBusy(true);
        try {
            await exportMarkdownZipWithOptions(options);
            onClose();
        } finally {
            setBusy(false);
        }
    }

    return (
        <Modal open={open} onClose={onClose} title={t("modals:export.mdTitle")}>
            <div data-testid="markdown-export-modal" className="space-y-4">
                <p className="text-sm text-[var(--muted)]">{t("modals:export.mdDesc")}</p>

                <div className="space-y-3">
                    <label className="flex items-center gap-3 rounded-xl bg-[var(--field)] px-4 py-3 hover:bg-[var(--hover)]">
                        <input
                            data-testid="markdown-export-include-frontmatter"
                            type="checkbox"
                            checked={options.includeFrontmatter}
                            onChange={(e) => setOptions({ ...options, includeFrontmatter: e.target.checked })}
                            className="h-4 w-4 accent-[var(--accent)]"
                        />
                        <div className="flex-1">
                            <div className="text-sm text-[var(--text)]">{t("modals:export.mdIncludeFrontmatter")}</div>
                            <div className="text-xs text-[var(--muted)]">{t("modals:export.mdIncludeFrontmatterDesc")}</div>
                        </div>
                    </label>

                    <label className="flex items-center gap-3 rounded-xl bg-[var(--field)] px-4 py-3 hover:bg-[var(--hover)]">
                        <input
                            data-testid="markdown-export-include-attachments"
                            type="checkbox"
                            checked={options.includeAttachments}
                            onChange={(e) => setOptions({ ...options, includeAttachments: e.target.checked })}
                            className="h-4 w-4 accent-[var(--accent)]"
                        />
                        <div className="flex-1">
                            <div className="text-sm text-[var(--text)]">{t("modals:export.mdIncludeAttachments")}</div>
                            <div className="text-xs text-[var(--muted)]">{t("modals:export.mdIncludeAttachmentsDesc")}</div>
                        </div>
                    </label>
                </div>

                <div className="flex justify-end gap-2 pt-2">
                    <button
                        data-testid="markdown-export-cancel-btn"
                        className="rounded-full px-4 py-2 text-sm text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
                        type="button"
                        onClick={onClose}
                    >
                        {t("common:buttons.cancel")}
                    </button>
                    <button
                        data-testid="markdown-export-btn"
                        className="inline-flex items-center gap-2 rounded-full bg-[var(--accent)] px-4 py-2 text-sm text-white hover:opacity-90 disabled:cursor-not-allowed disabled:opacity-50"
                        type="button"
                        disabled={busy}
                        onClick={handleExport}
                    >
                        <Download className="h-4 w-4" />
                        {busy ? t("common:buttons.exporting", { defaultValue: t("modals:export.exportBtn") }) : t("modals:export.exportBtn")}
                    </button>
                </div>
            </div>
        </Modal>
    );
}
