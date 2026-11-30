import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { setup } from "../test/test-utils";
import { SettingsPage } from "./SettingsPage";
import { useSettingsStore } from "../stores/settingsStore";
import { DEFAULT_AI_CONFIG, useAiStore } from "../stores/aiStore";
import { DEFAULT_SHORTCUTS } from "../utils/shortcutRegistry";
import { mockIPC } from "@tauri-apps/api/mocks";

vi.mock("@tauri-apps/plugin-opener", () => ({
    openPath: vi.fn(),
}));

describe("SettingsPage", () => {
    const updateSettingMock = vi.fn();
    const updateSqlLoggingMock = vi.fn();
    const updateAutoBackupConfigMock = vi.fn();
    const saveRemoteBackupPasswordMock = vi.fn();
    const clearRemoteBackupPasswordMock = vi.fn();
    const testRemoteBackupMock = vi.fn();
    const updateAiConfigMock = vi.fn(async () => true);
    const saveAiApiKeyMock = vi.fn(async () => true);
    const clearAiApiKeyMock = vi.fn(async () => true);

    beforeEach(() => {
        vi.clearAllMocks();
        useSettingsStore.setState({
            settings: {
                accentColor: "#386c5f",
                fontFamily: "Noto Sans SC",
                fontMono: "JetBrains Mono",
                fontSize: 16,
                contentWidthProgress: 0,
                showDocumentOutline: true,
                editorSidebarTab: "outline",
                dockPanelWidth: 352,
                aiChatModel: "",
                minimizeToTray: false,
                closeKeepRunning: false,
                autoBackup: false,
                autostart: false,
                autoUpdateEnabled: false,
                floatingBall: false,
                floatingBallPosition: null,
                customAccentColors: [],
                sqlLogging: {
                    enabled: false,
                    toConsole: false,
                    toFile: true,
                    pretty: false,
                    maxLen: 4000,
                },
                shortcuts: { ...DEFAULT_SHORTCUTS },
                locale: "zh-CN",
                savedSearches: [],
            },
            dbSize: "1.2 MB",
            dbPath: "D:\\data\\quanta_note.sqlite",
            autoBackupConfig: {
                enabled: false,
                interval_days: 7,
                max_backups: 10,
                expire_days: 90,
                last_backup_at: null,
                remote: {
                    enabled: false,
                    endpoint: "",
                    remote_path: "quantanote/backups",
                    username: "",
                    password_configured: false,
                    last_upload_at: null,
                    last_upload_filename: null,
                    last_upload_error: null,
                },
            },
            backupDirPath: "D:\\data\\backups",
            backupFiles: [],
            logDir: "D:\\data",
            sqlLogPath: "D:\\data\\quanta-note-sql.log",
            init: vi.fn(),
            updateSetting: updateSettingMock,
            updateSettings: vi.fn(),
            addCustomColor: vi.fn(),
            removeCustomColor: vi.fn(),
            refreshDbSize: vi.fn(),
            fetchDbPath: vi.fn(),
            optimizeDb: vi.fn(),
            fetchExportSizeEstimate: vi.fn(),
            exportDataWithOptions: vi.fn(),
            importDataWithOptions: vi.fn(),
            fetchAutoBackupConfig: vi.fn(),
            updateAutoBackupConfig: updateAutoBackupConfigMock,
            saveRemoteBackupPassword: saveRemoteBackupPasswordMock,
            clearRemoteBackupPassword: clearRemoteBackupPasswordMock,
            testRemoteBackup: testRemoteBackupMock,
            triggerBackupNow: vi.fn(),
            fetchBackupDirPath: vi.fn(),
            fetchBackups: vi.fn(),
            deleteBackup: vi.fn(),
            verifyBackup: vi.fn(),
            fetchDiagnosticsPaths: vi.fn(),
            fetchStorageConsistency: vi.fn(),
            repairStorageConsistency: vi.fn(),
            updateSqlLogging: updateSqlLoggingMock,
            clearSqlLogFile: vi.fn(),
        });
        useAiStore.setState({
            config: DEFAULT_AI_CONFIG,
            fetchConfig: vi.fn(),
            updateConfig: updateAiConfigMock,
            saveApiKey: saveAiApiKeyMock,
            clearApiKey: clearAiApiKeyMock,
        });
    });

    it("renders appearance section by default", () => {
        setup(<SettingsPage />);
        expect(screen.getAllByText("外观").length).toBeGreaterThan(0);
        expect(screen.getByText("强调色")).toBeInTheDocument();
    });

    it("仅在打开备份管理器时加载备份列表", async () => {
        const store = useSettingsStore.getState();
        const { user } = setup(<SettingsPage />);
        expect(store.fetchBackups).not.toHaveBeenCalled();
        expect(store.refreshDbSize).not.toHaveBeenCalled();
        await user.click(screen.getByTestId("settings-nav-5"));
        expect(store.refreshDbSize).toHaveBeenCalled();
        expect(store.fetchBackups).not.toHaveBeenCalled();
        await user.click(screen.getByTestId("settings-backup-manager-btn"));
        expect(store.fetchBackups).toHaveBeenCalledTimes(1);
    });

    it("备份列表读取期间显示加载状态", async () => {
        let finish!: () => void;
        useSettingsStore.setState({ fetchBackups: vi.fn(() => new Promise<void>((resolve) => { finish = resolve; })) });
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByTestId("settings-nav-5"));
        await user.click(screen.getByTestId("settings-backup-manager-btn"));
        expect(screen.getByTestId("backup-loading")).toBeInTheDocument();
        finish();
        expect(await screen.findByTestId("backup-empty")).toBeInTheDocument();
    });

    it("手动备份完成前不能重复启动", async () => {
        let finish!: () => void;
        const triggerBackupNow = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
        useSettingsStore.setState({ triggerBackupNow });
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByTestId("settings-nav-5"));
        const button = screen.getByTestId("settings-backup-now-btn");
        await user.click(button);
        expect(button).toBeDisabled();
        expect(triggerBackupNow).toHaveBeenCalledTimes(1);
        finish();
        await vi.waitFor(() => expect(button).not.toBeDisabled());
    });

    it("updates the shared content width setting from a preset", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("编辑器"));
        await user.click(screen.getByTestId("settings-content-width-control-preset-comfortable"));
        expect(updateSettingMock).toHaveBeenCalledWith("contentWidthProgress", 25);
    });

    it("toggles the document outline visibility setting", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("编辑器"));
        const toggle = screen.getByTestId("settings-document-outline-toggle");

        expect(toggle).toHaveAttribute("aria-checked", "true");
        await user.click(toggle);

        expect(updateSettingMock).toHaveBeenCalledWith("showDocumentOutline", false);
    });

    it("switches to editor section and shows fonts", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("编辑器"));
        expect(screen.getByText("界面字体")).toBeInTheDocument();
    });

    it("changes accent color on click", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByTitle("蓝色"));
        expect(updateSettingMock).toHaveBeenCalledWith(
            "accentColor",
            "#2563eb",
        );
    });

    it("toggles window behavior", async () => {
        const { user, container } = setup(<SettingsPage />);
        const toggles = container.querySelectorAll(
            "button[class*='relative h-6 w-11']",
        );
        if (toggles.length > 0) {
            await user.click(toggles[0]);
            expect(updateSettingMock).toHaveBeenCalled();
        }
    });

    it("updates floating ball coordinates", async () => {
        setup(<SettingsPage />);
        fireEvent.change(screen.getByTestId("floating-ball-x-input"), {
            target: { value: "120" },
        });
        expect(updateSettingMock).toHaveBeenCalledWith(
            "floatingBallPosition",
            { x: 120, y: 0 },
        );
    });

    it("switches to data section and shows export", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("数据与备份"));
        expect(screen.getByText("立即备份")).toBeInTheDocument();
        expect(screen.getByText("导出")).toBeInTheDocument();
        expect(screen.getByText("SQL 日志")).toBeInTheDocument();
    });

    it("toggles sql logging", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("数据与备份"));
        const sqlRow = screen.getByText("SQL 日志").closest("div[class*='flex']");
        const toggle = sqlRow?.querySelector("button");
        expect(toggle).toBeTruthy();
        await user.click(toggle as HTMLButtonElement);
        expect(updateSqlLoggingMock).toHaveBeenCalledWith({ enabled: true });
    });

    it("records a custom shortcut and reports conflicts", async () => {
        const { user } = setup(<SettingsPage />);
        await user.click(screen.getByText("快捷键"));

        const paletteRecorder = screen.getByTestId("shortcut-recorder-global-openPalette");
        await user.click(paletteRecorder);
        fireEvent.keyDown(paletteRecorder, { key: "p", ctrlKey: true });
        expect(updateSettingMock).toHaveBeenCalledWith(
            "shortcuts",
            expect.objectContaining({ "global.openPalette": "Mod+P" }),
        );

        const newNoteRecorder = screen.getByTestId("shortcut-recorder-global-newNote");
        await user.click(newNoteRecorder);
        fireEvent.keyDown(newNoteRecorder, { key: "p", ctrlKey: true });
        expect(screen.getByTestId("shortcut-conflict-global-openPalette")).toBeInTheDocument();
    });

    it("shows storage consistency counts and file details", async () => {
        useSettingsStore.setState({
            storageReport: {
                missingFiles: [{
                    path: "attachments/item/missing.png",
                    attachmentId: "att-missing",
                    itemId: "item",
                    filename: "missing.png",
                    sizeBytes: 12,
                    reason: "数据库记录存在，但附件文件不存在",
                }],
                orphanFiles: [],
                brokenReferences: [],
                scannedFiles: 1,
                storageBytes: 12,
            },
        });
        const { user } = setup(<SettingsPage />);

        await user.click(screen.getByText("数据与备份"));
        expect(screen.getByTestId("storage-missing-count")).toHaveTextContent("1");
        expect(screen.getByTestId("storage-missing-details")).toHaveTextContent("missing.png");
    });

    it("shows the latest successful backup metadata and the last failure reason", async () => {
        useSettingsStore.setState({
            autoBackupConfig: {
                enabled: false,
                interval_days: 7,
                max_backups: 10,
                expire_days: 90,
                last_backup_at: "2026-08-30T08:30:00Z",
                last_backup_filename: "manual-backup-2026-08-30T08-30-00-ab12cd34.zip",
                last_backup_size: 2048,
                last_backup_error: "附件哈希校验失败: image.png",
                remote: {
                    enabled: false,
                    endpoint: "",
                    remote_path: "quantanote/backups",
                    username: "",
                    password_configured: false,
                    last_upload_at: null,
                    last_upload_filename: null,
                    last_upload_error: null,
                },
            },
        });
        const { user } = setup(<SettingsPage />);

        await user.click(screen.getByText("数据与备份"));
        expect(screen.getByTestId("backup-last-success")).toHaveTextContent("manual-backup-");
        expect(screen.getByTestId("backup-last-success")).toHaveTextContent("2.0 KB");
        expect(screen.getByTestId("backup-last-error")).toHaveTextContent("附件哈希校验失败");
    });

    it("saves WebDAV config and password separately", async () => {
        useSettingsStore.setState({
            autoBackupConfig: {
                ...useSettingsStore.getState().autoBackupConfig!,
                remote: {
                    ...(useSettingsStore.getState().autoBackupConfig?.remote ?? {
                        endpoint: "",
                        remote_path: "quantanote/backups",
                        username: "",
                        password_configured: false,
                        last_upload_at: null,
                        last_upload_filename: null,
                        last_upload_error: null,
                    }),
                    enabled: true,
                },
            },
        });
        const { user } = setup(<SettingsPage />);

        await user.click(screen.getByTestId("settings-nav-6"));
        await user.click(screen.getByTestId("remote-backup-config-btn"));
        await user.type(screen.getByTestId("remote-backup-endpoint"), "https://dav.example.com/dav");
        await user.type(screen.getByTestId("remote-backup-password"), "secret");

        await user.click(screen.getByTestId("remote-backup-save-config-btn"));
        expect(updateAutoBackupConfigMock).toHaveBeenCalledWith(
            expect.objectContaining({
                remote: expect.objectContaining({
                    enabled: true,
                    endpoint: "https://dav.example.com/dav",
                }),
            }),
        );
        expect(saveRemoteBackupPasswordMock).not.toHaveBeenCalled();

        await user.click(screen.getByTestId("remote-backup-save-password-btn"));
        expect(saveRemoteBackupPasswordMock).toHaveBeenCalledWith("secret");
    });

    it("configures AI summary and stores the API key separately", async () => {
        const addedKey = vi.fn();
        mockIPC((cmd, args) => {
            if (cmd === "list_ai_api_keys") return [];
            if (cmd === "add_ai_api_key") { addedKey(args); return null; }
            return null;
        });
        const { user } = setup(<SettingsPage />);

        await user.click(screen.getByText("AI 服务"));
        await user.click(screen.getByTestId("ai-summary-toggle"));
        expect(screen.getByTestId("ai-summary-endpoint")).toHaveValue("");
        expect(screen.getByTestId("ai-summary-endpoint")).not.toHaveAttribute("placeholder");
        expect(updateAiConfigMock).toHaveBeenCalledWith(
            expect.objectContaining({ enabled: true }),
        );

        // 模型经模型管理对话框选择（fireEvent 规避 Modal 自动聚焦与 userEvent 计时冲突）
        await user.click(screen.getByTestId("ai-summary-model"));
        fireEvent.change(screen.getByTestId("model-manager-manual-input"), { target: { value: "local-model" } });
        fireEvent.click(screen.getByTestId("model-manager-manual-use-btn"));
        expect(updateAiConfigMock).toHaveBeenCalledWith(
            expect.objectContaining({ model: "local-model" }),
        );

        // API 密钥经密钥对话框保存
        await user.click(screen.getByTestId("ai-api-key-manage-btn"));
        await screen.findByTestId("ai-api-key-list");
        await user.type(screen.getByTestId("ai-summary-api-key"), "sk-test");
        await user.click(screen.getByTestId("ai-summary-save-key-btn"));
        expect(addedKey).toHaveBeenCalledWith({ name: "密钥 1", apiKey: "sk-test" });
    });
});
