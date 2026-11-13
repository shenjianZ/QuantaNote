import { cleanupAll, seedItem, tauriInvoke, notifyDataChanged } from "../helpers/commands.js";
import TopBar from "../helpers/page-objects/TopBar.js";
import LibraryPage from "../helpers/page-objects/LibraryPage.js";
import DocumentEditorPage from "../helpers/page-objects/DocumentEditorPage.js";
import SettingsPage from "../helpers/page-objects/SettingsPage.js";
import { observePause } from "../helpers/config.js";

describe("Export formats: markdown/html/image menu + markdown ZIP", () => {
  before(async () => {
    await cleanupAll();
    await seedItem({
      title: "多格式导出笔记",
      content: "---\nstatus: done\n---\n# 标题\n\n正文与 **加粗**，附件引用 ![图](attachment://att-e2e-missing)",
    });
    await seedItem({ title: "第二篇导出笔记", content: "普通内容" });
    await notifyDataChanged();
    await TopBar.navLibrary();
  });

  after(async () => {
    await cleanupAll();
  });

  it("editor export menu opens with three format options and closes via Escape", async () => {
    await LibraryPage.clickItem("多格式导出笔记");
    await LibraryPage.clickEdit();
    await browser.waitUntil(
      async () => (await $("[data-testid='doc-export-btn']")).isDisplayed(),
      { timeout: 8000, timeoutMsg: "Export menu button did not appear" },
    );

    await $("[data-testid='doc-export-btn']").then((btn) => btn.click());
    await observePause();
    await expect($("[data-testid='doc-export-md-btn']")).toBeDisplayed();
    await expect($("[data-testid='doc-export-html-btn']")).toBeDisplayed();
    await expect($("[data-testid='doc-export-image-btn']")).toBeDisplayed();
    await expect($("[data-testid='doc-export-pdf-btn']")).toBeDisplayed();

    await browser.keys(["Escape"]);
    await expect($("[data-testid='doc-export-dropdown']")).not.toBeDisplayed();

    await DocumentEditorPage.clickBack();
    await LibraryPage.closeReader();
  });

  it("export_note_pdf command completes for the seeded note", async () => {
    const dbPath = await tauriInvoke("get_db_path", {});
    const dir = dbPath.replace(/[\\/][^\\/]+$/, "");
    const items = await tauriInvoke("get_items", { itemType: null, limit: 10, offset: 0 });
    const target = items.find((item) => item.title === "多格式导出笔记");
    expect(target).toBeDefined();
    await tauriInvoke("export_note_pdf", {
      itemId: target.id,
      path: `${dir}/exports/e2e-export-note.pdf`,
    });
    // 命令无异常即通过；PDF 文件头校验由 Rust 冒烟测试覆盖
  });

  it("export_markdown_zip command returns summary with seeded notes", async () => {
    const dbPath = await tauriInvoke("get_db_path", {});
    const dir = dbPath.replace(/[\\/][^\\/]+$/, "");
    const summary = await tauriInvoke("export_markdown_zip", {
      path: `${dir}/exports/e2e-export-formats.zip`,
      options: { include_frontmatter: true, include_attachments: true },
    });
    expect(summary.note_count).toBeGreaterThanOrEqual(2);
    // att-e2e-missing 不存在于附件表，附件不应计入
    expect(summary.attachment_count).toBe(0);
  });

  it("settings markdown export modal shows options and cancels", async () => {
    await TopBar.openSettings();
    await SettingsPage.selectSection("数据");

    await $("[data-testid='settings-export-markdown-btn']").then((btn) => btn.click());
    await observePause();
    await expect($("[data-testid='markdown-export-modal']")).toBeDisplayed();
    expect(await $("[data-testid='markdown-export-include-frontmatter']").isSelected()).toBe(true);
    expect(await $("[data-testid='markdown-export-include-attachments']").isSelected()).toBe(true);

    await $("[data-testid='markdown-export-include-frontmatter']").then((box) => box.click());
    await observePause();
    expect(await $("[data-testid='markdown-export-include-frontmatter']").isSelected()).toBe(false);

    await $("[data-testid='markdown-export-cancel-btn']").then((btn) => btn.click());
    await observePause();
    await expect($("[data-testid='markdown-export-modal']")).not.toBeDisplayed();
  });
});
