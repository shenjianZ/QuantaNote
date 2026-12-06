import { createElement } from "react";
import { save } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import i18n from "i18next";
import { getDbPath, saveBinaryFile, saveToFile } from "../services/tauriCommands";
import type { MarkdownAttachment } from "./markdownAttachments";
import { useToastStore } from "../stores/toastStore";
import { isMobile } from "./platform";

/** 与 Rust 端 sanitize_markdown_filename 对齐：ASCII 白名单 + 非 ASCII 保留 + Windows 非法字符过滤。 */
export function sanitizeExportFilename(name: string): string {
  let cleaned = "";
  for (const c of name) {
    const code = c.charCodeAt(0);
    if (code < 32 || code === 127) continue;
    if (code < 128) {
      if (/[A-Za-z0-9\-_. ()\[\]+,]/.test(c)) cleaned += c;
    } else {
      cleaned += c;
    }
  }
  const trimmed = cleaned.trim().replace(/\.+$/, "").trimEnd();
  if (!trimmed) return "未命名";
  const chars = Array.from(trimmed);
  return chars.length > 80 ? chars.slice(0, 80).join("") : trimmed;
}

interface ExportContext {
  title: string;
  content: string;
  attachments?: readonly MarkdownAttachment[];
  lang?: "zh_CN" | "en_US";
}

function toast(kind: "success" | "error", path?: string, error?: unknown) {
  const store = useToastStore.getState();
  if (kind === "success") {
    store.addToast("success", i18n.t("document:export.success"));
    if (path) store.addToast("info", path);
  } else {
    // 透传后端具体失败原因（路径无效/磁盘错误/排版失败等），避免笼统的"导出失败"
    const reason = error === undefined ? "" : String(error).replace(/^Error:?\s*/i, "").trim();
    store.addToast(
      "error",
      reason ? `${i18n.t("document:export.failed")}: ${reason}` : i18n.t("document:export.failed"),
    );
  }
}

/** 移动端无保存对话框：导出到数据目录 exports/ 下并提示路径。 */
async function mobileExportPath(filename: string): Promise<string | null> {
  try {
    const dbPath = await getDbPath();
    const dir = dbPath.replace(/[\\/][^\\/]+$/, "");
    return `${dir}/exports/${filename}`;
  } catch {
    return null;
  }
}

/** 单篇笔记导出 Markdown：Rust 端负责附件复制到 <md 同名>_assets/ 并重写引用。 */
export async function exportNoteAsMarkdown(
  options: ExportContext & { includeFrontmatter?: boolean; itemId: string },
): Promise<boolean> {
  const { title, itemId, includeFrontmatter = true } = options;
  const filename = `${sanitizeExportFilename(title)}.md`;
  try {
    const path = isMobile()
      ? await mobileExportPath(filename)
      : await save({
          defaultPath: filename,
          filters: [{ name: "Markdown", extensions: ["md"] }],
        });
    if (!path) return false;
    const summary = await invoke<{ noteCount: number; attachmentCount: number }>(
      "export_note_markdown",
      { itemId, path, includeFrontmatter },
    );
    if (summary.attachmentCount > 0) {
      useToastStore
        .getState()
        .addToast("info", i18n.t("document:export.mdAttachmentsExported", { count: summary.attachmentCount }));
    }
    toast("success", isMobile() ? path : undefined);
    return true;
  } catch (error) {
    console.error("Markdown export failed:", error);
    toast("error", undefined, error);
    return false;
  }
}

export async function exportNoteAsHtml(options: ExportContext): Promise<boolean> {
  const { title, content, attachments = [], lang = "zh_CN" } = options;
  try {
    const { buildNoteHtmlDocument } = await import("./exportHtml");
    const html = await buildNoteHtmlDocument({ title, content, attachments, lang });
    const filename = `${sanitizeExportFilename(title)}.html`;
    if (isMobile()) {
      const path = await mobileExportPath(filename);
      if (!path) throw new Error("no export dir");
      await saveToFile(path, html);
      toast("success", path);
      return true;
    }
    const path = await save({
      defaultPath: filename,
      filters: [{ name: "HTML", extensions: ["html"] }],
    });
    if (!path) return false;
    await saveToFile(path, html);
    toast("success");
    return true;
  } catch (error) {
    console.error("HTML export failed:", error);
    toast("error", undefined, error);
    return false;
  }
}

function base64ToBytes(dataUrl: string): Uint8Array {
  const base64 = dataUrl.slice(dataUrl.indexOf(",") + 1);
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

async function waitForRenderedImages(host: HTMLElement) {
  const images = Array.from(host.querySelectorAll("img"));
  await Promise.all(
    images.map((image) => {
      if (image.complete && image.naturalWidth > 0) {
        return image.decode?.().catch(() => {}) ?? Promise.resolve();
      }
      return new Promise<void>((resolve) => {
        image.onload = () => resolve();
        image.onerror = () => resolve();
      });
    }),
  );
  // mermaid 等异步图表给一点渲染余量
  await new Promise((resolve) => window.setTimeout(resolve, 240));
  await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
}

async function renderExportCardToCanvas(options: ExportContext): Promise<HTMLCanvasElement> {
  const [{ default: html2canvas }, { createRoot }, { MarkdownRenderer }] = await Promise.all([
    import("html2canvas-pro"),
    import("react-dom/client"),
    import("../components/common/MarkdownRenderer"),
  ]);
  const { title, content, attachments = [], lang = "zh_CN" } = options;

  const host = document.createElement("div");
  host.setAttribute("data-theme", "light");
  host.style.cssText = "position:fixed;left:-10000px;top:0;width:760px;background:#ffffff;";
  document.body.appendChild(host);

  const date = new Date().toLocaleDateString(lang === "en_US" ? "en-US" : "zh-CN", {
    year: "numeric",
    month: "long",
    day: "numeric",
  });
  const footerText = lang === "en_US" ? "Exported from QuantaNote" : "由 QuantaNote 导出";

  const card = createElement(
    "div",
    {
      "data-testid": "qn-export-image-card",
      style: {
        width: "720px",
        margin: "0 auto",
        padding: "48px 44px",
        background: "#ffffff",
        color: "#171717",
        fontFamily: '"Noto Sans SC", -apple-system, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif',
      },
    },
    createElement(
      "div",
      { style: { borderBottom: "1px solid rgba(23,23,23,0.09)", paddingBottom: "20px", marginBottom: "24px" } },
      createElement("div", { style: { fontSize: "26px", fontWeight: 700, lineHeight: 1.35 } }, title),
      createElement("div", { style: { fontSize: "13px", color: "#6b7280", marginTop: "8px" } }, date),
    ),
    createElement(MarkdownRenderer, { content, theme: "light", attachments }),
    createElement(
      "div",
      { style: { marginTop: "40px", paddingTop: "14px", borderTop: "1px solid rgba(23,23,23,0.09)", fontSize: "12px", color: "#a3a3a3", textAlign: "center" } },
      footerText,
    ),
  );

  try {
    const root = createRoot(host);
    root.render(card);
    await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
    await waitForRenderedImages(host);

    const cardElement = host.firstElementChild as HTMLElement | null;
    if (!cardElement) throw new Error("export card not rendered");
    // 超长笔记保护：canvas 高度存在浏览器上限（Chromium ~16384px / 面积上限），
    // 超过时按比例降采样，避免产出被静默截断的长图
    const PREFERRED_SCALE = 2;
    const MAX_CANVAS_HEIGHT = 16000;
    const contentHeight = Math.max(cardElement.scrollHeight, cardElement.offsetHeight);
    const scale = Math.max(1, Math.min(PREFERRED_SCALE, MAX_CANVAS_HEIGHT / (contentHeight * PREFERRED_SCALE)));
    return await html2canvas(cardElement, {
      scale,
      backgroundColor: "#ffffff",
      logging: false,
      useCORS: true,
    });
  } finally {
    host.remove();
  }
}

export async function exportNoteAsImage(options: ExportContext): Promise<boolean> {
  try {
    const canvas = await renderExportCardToCanvas(options);
    const dataUrl = canvas.toDataURL("image/png");
    if (!dataUrl.startsWith("data:image/png")) throw new Error("canvas export failed");
    const bytes = base64ToBytes(dataUrl);
    const filename = `${sanitizeExportFilename(options.title)}.png`;
    if (isMobile()) {
      const path = await mobileExportPath(filename);
      if (!path) throw new Error("no export dir");
      await saveBinaryFile(path, bytes);
      toast("success", path);
      return true;
    }
    const path = await save({
      defaultPath: filename,
      filters: [{ name: "PNG", extensions: ["png"] }],
    });
    if (!path) return false;
    await saveBinaryFile(path, bytes);
    toast("success");
    return true;
  } catch (error) {
    console.error("Image export failed:", error);
    toast("error", undefined, error);
    return false;
  }
}

/** 单篇笔记导出 PDF（Rust 端 typst 排版，后台线程执行，秒级耗时）。 */
export async function exportNoteAsPdf(options: ExportContext & { itemId: string }): Promise<boolean> {
  const filename = `${sanitizeExportFilename(options.title)}.pdf`;
  const workingToast = () =>
    useToastStore.getState().addToast("info", i18n.t("document:export.pdfWorking"));
  try {
    if (isMobile()) {
      const path = await mobileExportPath(filename);
      if (!path) throw new Error("no export dir");
      workingToast();
      await invoke<void>("export_note_pdf", { itemId: options.itemId, path });
      toast("success", path);
      return true;
    }
    const path = await save({
      defaultPath: filename,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (!path) return false;
    workingToast();
    await invoke<void>("export_note_pdf", { itemId: options.itemId, path });
    toast("success");
    return true;
  } catch (error) {
    console.error("PDF export failed:", error);
    toast("error", undefined, error);
    return false;
  }
}
