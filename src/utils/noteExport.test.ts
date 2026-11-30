import { beforeEach, describe, expect, it, vi } from "vitest";
import { save } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import i18n from "../i18n";
import { useToastStore } from "../stores/toastStore";
import { exportNoteAsMarkdown, exportNoteAsPdf, sanitizeExportFilename } from "./noteExport";

vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), convertFileSrc: vi.fn() }));

describe("sanitizeExportFilename", () => {
  it("保留中文与全角标点", () => {
    expect(sanitizeExportFilename("项目 笔记（一）")).toBe("项目 笔记（一）");
    expect(sanitizeExportFilename("会议纪要·2026")).toBe("会议纪要·2026");
  });

  it("过滤 Windows 非法字符与控制字符", () => {
    expect(sanitizeExportFilename('a<b>c:d"e/f\\g|h?i*j')).toBe("abcdefghij");
    expect(sanitizeExportFilename("line\nbreak\ttab")).toBe("linebreaktab");
  });

  it("空标题与结尾点处理", () => {
    expect(sanitizeExportFilename("   ")).toBe("未命名");
    expect(sanitizeExportFilename("...")).toBe("未命名");
    expect(sanitizeExportFilename("结尾点...")).toBe("结尾点");
  });

  it("超长标题按字符数截断到 80", () => {
    const long = "字".repeat(120);
    expect(Array.from(sanitizeExportFilename(long)).length).toBe(80);
  });
});

describe("笔记导出提示", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    useToastStore.setState({ toasts: [] });
    vi.mocked(save).mockResolvedValue("test.pdf");
  });

  it.each([
    ["zh-CN", "笔记导出成功", "笔记导出失败"],
    ["en", "Note exported successfully", "Failed to export note"],
  ])("%s PDF 成功和失败提示使用笔记文案", async (lang, success, failure) => {
    await i18n.changeLanguage(lang);
    vi.mocked(invoke).mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("disk full"));
    const options = { itemId: "1", title: "test", content: "" };
    expect(await exportNoteAsPdf(options)).toBe(true);
    expect(useToastStore.getState().toasts.some((t) => t.message === success)).toBe(true);
    expect(await exportNoteAsPdf(options)).toBe(false);
    expect(useToastStore.getState().toasts.some((t) => t.message === `${failure}: disk full`)).toBe(true);
  });

  it("Markdown 使用同一笔记提示，ZIP 备份文案保持不变", async () => {
    await i18n.changeLanguage("zh-CN");
    vi.mocked(invoke).mockResolvedValue({ noteCount: 1, attachmentCount: 0 });
    expect(await exportNoteAsMarkdown({ itemId: "1", title: "test", content: "" })).toBe(true);
    expect(useToastStore.getState().toasts.some((t) => t.message === "笔记导出成功")).toBe(true);
    expect(i18n.t("common:toast.exportSuccess")).toBe("数据已导出到 ZIP 文件");
  });
});
