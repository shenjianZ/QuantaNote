import { cleanupAll, resetAppState, getSyncConfig } from "../helpers/commands.js";
import { observePause } from "../helpers/config.js";
import TopBar from "../helpers/page-objects/TopBar.js";
import SettingsPage from "../helpers/page-objects/SettingsPage.js";

async function pickBackendOption(label) {
    const trigger = await $("[data-testid='sync-backend-row'] button");
    await trigger.click();
    await observePause();
    // 选项渲染在下拉容器（shadow-xl）内，避免与显示当前值的触发按钮混淆
    const option = await $(`//div[contains(@class, 'shadow-xl')]//button[normalize-space(.)='${label}']`);
    await option.click();
    await observePause();
}

describe("WebDAV sync settings", () => {
    before(async () => {
        await cleanupAll();
        await resetAppState();
        await TopBar.openSettings();
        await SettingsPage.selectSection("同步");
    });

    after(async () => {
        await resetAppState();
        await cleanupAll();
    });

    it("shows backend selector with server mode by default", async () => {
        const row = await $("[data-testid='sync-backend-row']");
        await expect(row).toBeDisplayed();
        const config = await getSyncConfig();
        expect(config.backend ?? "http").toBe("http");
    });

    it("switching to WebDAV shows config card and hides server/auth sections", async () => {
        await pickBackendOption("WebDAV");

        await expect($("[data-testid='webdav-config-card']")).toBeDisplayed();
        await expect($("[data-testid='webdav-endpoint-input']")).toBeDisplayed();
        await expect($("[data-testid='webdav-username-input']")).toBeDisplayed();
        await expect($("[data-testid='webdav-remote-dir-input']")).toBeDisplayed();
        await expect($("[data-testid='webdav-password-input']")).toBeDisplayed();

        // HTTP 专属区块隐藏
        await expect($("[data-testid='sync-server-url-input']")).not.toBeDisplayed();
        await expect($("[data-testid='sync-login-btn']")).not.toBeDisplayed();
        await expect($("[data-testid='sync-devices']")).not.toBeDisplayed();

        const config = await getSyncConfig();
        expect(config.backend).toBe("webdav");
    });

    it("switching back to server mode restores http sections", async () => {
        await pickBackendOption("自建服务器");

        await expect($("[data-testid='sync-server-url-input']")).toBeDisplayed();
        await expect($("[data-testid='webdav-config-card']")).not.toBeDisplayed();
        const config = await getSyncConfig();
        expect(config.backend ?? "http").toBe("http");
    });
});
