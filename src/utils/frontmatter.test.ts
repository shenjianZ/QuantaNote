import { describe, expect, it } from "vitest";
import {
  parseNoteProperties,
  stripFrontmatter,
  updateNoteProperties,
} from "./frontmatter";

describe("frontmatter", () => {
  it("解析状态、优先级、截止日期和别名", () => {
    const content = `---
status: in_progress
priority: high
due: 2026-09-12
aliases:
  - 搜索
  - Search
---
# 正文`;

    expect(parseNoteProperties(content)).toEqual({
      status: "in-progress",
      priority: "high",
      dueDate: "2026-09-12",
      aliases: ["搜索", "Search"],
      ragEnabled: true,
    });
    expect(stripFrontmatter(content)).toBe("# 正文");
  });

  it("解析 rag 标记：多种否定了写法均视为排除", () => {
    expect(parseNoteProperties("---\nrag: false\n---\n正文").ragEnabled).toBe(false);
    expect(parseNoteProperties("---\nrag: \"false\"\n---\n正文").ragEnabled).toBe(false);
    expect(parseNoteProperties("---\nrag: no\n---\n正文").ragEnabled).toBe(false);
    expect(parseNoteProperties("---\nrag: PRIVATE\n---\n正文").ragEnabled).toBe(false);
    expect(parseNoteProperties("---\nrag: true\n---\n正文").ragEnabled).toBe(true);
    expect(parseNoteProperties("正文里出现 rag: false 不算").ragEnabled).toBe(true);
  });

  it("开关 rag 时写入与移除 rag 字段", () => {
    const content = "---\nstatus: done\n---\n正文";
    const excluded = updateNoteProperties(content, { ragEnabled: false });
    expect(excluded).toBe(`---
status: "done"
rag: false
---
正文`);
    // 恢复参与：rag 字段被移除而非写 true
    expect(updateNoteProperties(excluded, { ragEnabled: true })).toBe(`---
status: "done"
---
正文`);
  });

  it("不会把普通水平线误判为 Frontmatter", () => {
    const content = "---\n正文";
    expect(parseNoteProperties(content).status).toBe("inbox");
    expect(stripFrontmatter(content)).toBe(content);
  });

  it("更新属性时保留未管理字段并替换旧属性", () => {
    const content = `---
custom: keep
status: inbox
aliases:
  - old
---
正文`;
    expect(updateNoteProperties(content, { status: "done", aliases: ["new"] })).toBe(`---
custom: keep
status: "done"
aliases:
  - "new"
---
正文`);
  });

  it("恢复默认属性时移除受管理字段", () => {
    const content = `---
status: done
priority: high
due: 2026-09-12
---
正文`;
    expect(updateNoteProperties(content, {
      status: "inbox",
      priority: "none",
      dueDate: null,
      aliases: [],
    })).toBe("正文");
  });
});
