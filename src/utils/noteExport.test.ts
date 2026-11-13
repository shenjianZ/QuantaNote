import { describe, expect, it } from "vitest";
import { sanitizeExportFilename } from "./noteExport";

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
