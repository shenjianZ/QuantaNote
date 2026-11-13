import { cleanupAll, resetAppState, seedItem } from "../helpers/commands.js";
import { observePause } from "../helpers/config.js";
import TopBar from "../helpers/page-objects/TopBar.js";
import SettingsPage from "../helpers/page-objects/SettingsPage.js";
import LibraryPage from "../helpers/page-objects/LibraryPage.js";

describe("AI full-library retrieval (RAG) settings", () => {
    before(async () => {
        await cleanupAll();
        await resetAppState();
        await seedItem({ title: "RAG 测试笔记", content: "向量检索测试内容" });
        await TopBar.openSettings();
        await SettingsPage.selectSection("AI 服务");
    });

    after(async () => {
        await resetAppState();
        await cleanupAll();
    });

    it("shows embedding group with rag toggle and model status", async () => {
        const group = await $("[data-testid='ai-embedding-settings']");
        await expect(group).toBeDisplayed();

        const toggle = await $("[data-testid='ai-rag-toggle']");
        await expect(toggle).toBeDisplayed();
        expect(await toggle.getAttribute("aria-checked")).toBe("false");

        const statusText = await $("[data-testid='embedding-status-text']");
        await expect(statusText).toBeDisplayed();
        // E2E 环境未下载 90MB 模型，应显示未就绪状态
        expect(await statusText.getText()).toContain("未下载");
    });

    it("toggles rag setting on and persists", async () => {
        const toggle = await $("[data-testid='ai-rag-toggle']");
        await toggle.click();
        await observePause();
        expect(await toggle.getAttribute("aria-checked")).toBe("true");

        // 切走再切回设置页验证持久化
        await SettingsPage.selectSection("外观");
        await SettingsPage.selectSection("AI 服务");
        const toggleAgain = await $("[data-testid='ai-rag-toggle']");
        await browser.waitUntil(
            async () => (await toggleAgain.getAttribute("aria-checked")) === "true",
            { timeout: 5000 },
        );

        // 还原默认关闭
        await toggleAgain.click();
        await observePause();
    });

    it("chat panel shows rag toggle in plus menu", async () => {
        await TopBar.navLibrary();
        await LibraryPage.clickItem("RAG 测试笔记");
        await LibraryPage.clickEdit();

        const chatTab = await $("[data-testid='editor-sidebar-tab-chat']");
        await chatTab.click();
        await observePause();

        const input = await $("[data-testid='doc-ai-chat-input']");
        await expect(input).toBeDisplayed();

        // 打开加号菜单，验证全库检索开关存在并可切换
        const plusBtn = await $("[data-testid='doc-ai-chat-plus-btn']");
        await plusBtn.click();
        await observePause();
        const ragToggle = await $("[data-testid='doc-ai-chat-rag-toggle']");
        await expect(ragToggle).toBeDisplayed();
        expect(await ragToggle.getAttribute("aria-checked")).toBe("false");
        await ragToggle.click();
        await observePause();
        expect(await ragToggle.getAttribute("aria-checked")).toBe("true");
        // 还原
        await ragToggle.click();
        await observePause();
    });
});
