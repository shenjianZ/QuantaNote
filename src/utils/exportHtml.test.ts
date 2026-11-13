import { describe, expect, it, vi } from "vitest";
import { buildNoteHtmlDocument } from "./exportHtml";

vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("no asset protocol in jsdom")));

describe("buildNoteHtmlDocument", () => {
  it("生成含标题、正文与导出页脚的单文件 HTML", async () => {
    const html = await buildNoteHtmlDocument({
      title: "导出测试 <笔记>",
      content: "---\nstatus: inbox\n---\n# 标题\n\n正文 `code` 与 **加粗**",
      attachments: [],
      lang: "zh_CN",
    });

    expect(html.startsWith("<!DOCTYPE html>")).toBe(true);
    expect(html).toContain("<title>导出测试 &lt;笔记&gt;</title>");
    // frontmatter 不进入正文
    expect(html).not.toContain("status");
    expect(html).toContain("<h1>标题</h1>");
    expect(html).toContain("<strong>加粗</strong>");
    expect(html).toContain("由 QuantaNote 导出");
    expect(html).toContain("qn-export-header");
  });

  it("正文中的 attachment 引用在附件缺失时原样保留", async () => {
    const html = await buildNoteHtmlDocument({
      title: "附件",
      content: "![图](attachment://att-missing)",
      attachments: [],
      lang: "zh_CN",
    });
    expect(html).toContain("attachment://att-missing");
  });
});
