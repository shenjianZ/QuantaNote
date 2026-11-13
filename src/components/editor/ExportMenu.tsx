import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Download, FileCode, FileText, FileDown, Image } from "lucide-react";
import type { MarkdownAttachment } from "../../utils/markdownAttachments";
import { exportNoteAsHtml, exportNoteAsImage, exportNoteAsMarkdown, exportNoteAsPdf } from "../../utils/noteExport";
import { getVditorLang } from "../../utils/vditorConfig";

interface ExportMenuProps {
  itemId: string;
  title: string;
  content: string;
  attachments?: readonly MarkdownAttachment[];
  disabled?: boolean;
}

export function ExportMenu({ itemId, title, content, attachments = [], disabled = false }: ExportMenuProps) {
  const { t } = useTranslation("document");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    function handlePointerDown(event: PointerEvent) {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    }
    function handleKeyDown(event: KeyboardEvent) {
      if (event.key === "Escape") setOpen(false);
    }
    window.addEventListener("pointerdown", handlePointerDown);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [open]);

  async function run(action: () => Promise<boolean>) {
    setBusy(true);
    setOpen(false);
    try {
      await action();
    } finally {
      setBusy(false);
    }
  }

  const lang = getVditorLang();
  const context = { title, content, attachments, lang, itemId };

  const items = [
    {
      key: "markdown",
      testId: "doc-export-md-btn",
      icon: <FileText className="h-4 w-4" />,
      label: t("export.menuMarkdown"),
      onClick: () => run(() => exportNoteAsMarkdown(context)),
    },
    {
      key: "html",
      testId: "doc-export-html-btn",
      icon: <FileCode className="h-4 w-4" />,
      label: t("export.menuHtml"),
      onClick: () => run(() => exportNoteAsHtml(context)),
    },
    {
      key: "image",
      testId: "doc-export-image-btn",
      icon: <Image className="h-4 w-4" />,
      label: t("export.menuImage"),
      onClick: () => run(() => exportNoteAsImage(context)),
    },
    {
      key: "pdf",
      testId: "doc-export-pdf-btn",
      icon: <FileDown className="h-4 w-4" />,
      label: t("export.menuPdf"),
      onClick: () => run(() => exportNoteAsPdf(context)),
    },
  ];

  return (
    <div className="relative" ref={rootRef} data-testid="doc-export-menu">
      <button
        className="grid h-9 w-9 place-items-center rounded-full bg-transparent text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)] disabled:cursor-not-allowed disabled:opacity-45"
        type="button"
        data-testid="doc-export-btn"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("export.menuTitle")}
        title={t("export.menuTitle")}
        disabled={disabled || busy}
        onClick={() => setOpen((value) => !value)}
      >
        <Download className="h-4 w-4" />
      </button>
      {open && (
        <div
          role="menu"
          data-testid="doc-export-dropdown"
          className="absolute right-0 top-11 z-50 min-w-44 overflow-hidden rounded-xl border border-[var(--line)] bg-[var(--popover)] py-1 shadow-lg"
        >
          {items.map((item) => (
            <button
              key={item.key}
              role="menuitem"
              type="button"
              data-testid={item.testId}
              className="flex w-full items-center gap-2.5 px-3.5 py-2 text-left text-sm text-[var(--text)] hover:bg-[var(--hover)]"
              onClick={item.onClick}
            >
              {item.icon}
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
