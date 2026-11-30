import { mockIPC } from "@tauri-apps/api/mocks";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useItemStore } from "./itemStore";
import { normalizeSettings, useSettingsStore } from "./settingsStore";
import { useToastStore } from "./toastStore";
import { DEFAULT_SHORTCUTS } from "../utils/shortcutRegistry";

const saveMock = vi.fn();
const openMock = vi.fn();

vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (...args: unknown[]) => saveMock(...args),
  open: (...args: unknown[]) => openMock(...args),
}));

describe("settingsStore", () => {
  beforeEach(() => {
    saveMock.mockReset();
    openMock.mockReset();
    mockIPC(() => null);
    useSettingsStore.setState({
      settings: {
        fontFamily: "Noto Sans SC",
        fontMono: "JetBrains Mono",
        fontSize: 15,
        contentWidthProgress: 0,
        showDocumentOutline: true,
        accentColor: "#386c5f",
        customAccentColors: [],
        minimizeToTray: true,
        closeKeepRunning: false,
        autoBackup: true,
        autostart: false,
        autoUpdateEnabled: false,
        floatingBall: false,
        floatingBallPosition: null,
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
      dbSize: "计算中...",
    });
    useItemStore.setState({
      items: [],
      selectedItem: null,
      pinnedItems: [],
      recentItems: [],
      loading: false,
      error: null,
    });
  });

  it("persists and applies visual settings", () => {
    useSettingsStore.getState().updateSetting("accentColor", "#2563eb");

    expect(useSettingsStore.getState().settings.accentColor).toBe("#2563eb");
    expect(document.documentElement.style.getPropertyValue("--accent")).toBe("#2563eb");
  });

  it("applies interface font size scale from settings", () => {
    useSettingsStore.getState().updateSetting("fontSize", 16);

    const rootStyle = document.documentElement.style;
    expect(rootStyle.getPropertyValue("--font-size-base")).toBe("16px");
    expect(rootStyle.getPropertyValue("--font-size-md")).toBe("16px");
    expect(rootStyle.getPropertyValue("--font-size-sm")).toBe("16px");
    expect(rootStyle.getPropertyValue("--font-size-xs")).toBe("max(12px, calc(16px - 2px))");
    expect(rootStyle.getPropertyValue("--font-size-2xl")).toBe("calc(16px + 9px)");
    expect(rootStyle.getPropertyValue("--font-size-md-h1")).toBe("calc(16px + 13px)");
  });

  it("normalizes content width progress when updating settings", () => {
    useSettingsStore.getState().updateSetting("contentWidthProgress", 150);
    expect(useSettingsStore.getState().settings.contentWidthProgress).toBe(50);

    useSettingsStore.getState().updateSetting("contentWidthProgress", -20);
    expect(useSettingsStore.getState().settings.contentWidthProgress).toBe(0);
  });

  it("fills a missing content width setting with the default", () => {
    const normalized = normalizeSettings({
      ...useSettingsStore.getState().settings,
      contentWidthProgress: undefined as unknown as number,
    });

    expect(normalized.contentWidthProgress).toBe(0);
  });

  it("默认使用较温和的相似度阈值，并保留用户设置的零值", () => {
    const settings = useSettingsStore.getState().settings;
    expect(normalizeSettings({ ...settings, aiRagMinScore: undefined as unknown as number }).aiRagMinScore).toBe(0.3);
    expect(normalizeSettings({ ...settings, aiRagMinScore: 0 }).aiRagMinScore).toBe(0);
    expect(normalizeSettings({ ...settings, aiRagMinScore: "0" as unknown as number }).aiRagMinScore).toBe(0);
    expect(normalizeSettings({ ...settings, aiRagMinScore: NaN }).aiRagMinScore).toBe(0.3);
    expect(normalizeSettings({ ...settings, aiRagMinScore: null as unknown as number }).aiRagMinScore).toBe(0.3);
    expect(normalizeSettings({ ...settings, aiRagMinScore: 0.65 }).aiRagMinScore).toBe(0.65);
  });

  it("defaults the document outline to visible and preserves an explicit boolean", () => {
    const settings = useSettingsStore.getState().settings;
    const missing = normalizeSettings({ ...settings, showDocumentOutline: undefined as unknown as boolean });
    const hidden = normalizeSettings({ ...settings, showDocumentOutline: false });
    const invalid = normalizeSettings({ ...settings, showDocumentOutline: "false" as unknown as boolean });

    expect(missing.showDocumentOutline).toBe(true);
    expect(hidden.showDocumentOutline).toBe(false);
    expect(invalid.showDocumentOutline).toBe(true);
  });

  it("defaults the editor sidebar tab to outline and preserves a valid tab", () => {
    const settings = useSettingsStore.getState().settings;
    const missing = normalizeSettings({ ...settings, editorSidebarTab: undefined as unknown as string });
    const invalid = normalizeSettings({ ...settings, editorSidebarTab: "bogus" as unknown as string });
    const tags = normalizeSettings({ ...settings, editorSidebarTab: "tags" });

    expect(missing.editorSidebarTab).toBe("outline");
    expect(invalid.editorSidebarTab).toBe("outline");
    expect(tags.editorSidebarTab).toBe("tags");
  });

  it("clamps the dock panel width to the supported range", () => {
    const settings = useSettingsStore.getState().settings;
    const missing = normalizeSettings({ ...settings, dockPanelWidth: undefined as unknown as number });
    const tooSmall = normalizeSettings({ ...settings, dockPanelWidth: 100 });
    const tooLarge = normalizeSettings({ ...settings, dockPanelWidth: 9999 });
    const valid = normalizeSettings({ ...settings, dockPanelWidth: 420 });

    expect(missing.dockPanelWidth).toBe(352);
    expect(tooSmall.dockPanelWidth).toBe(288);
    expect(tooLarge.dockPanelWidth).toBe(512);
    expect(valid.dockPanelWidth).toBe(420);
  });

  it("exports data through dialog and save_to_file command", async () => {
    const calls: Array<{ cmd: string; args: unknown }> = [];
    saveMock.mockResolvedValue("D:\\backup.json");
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === "export_data") return "{\"items\":[]}";
      return null;
    });

    await useSettingsStore.getState().exportData();

    expect(saveMock).toHaveBeenCalled();
    expect(calls).toEqual([
      { cmd: "export_data", args: {} },
      { cmd: "save_to_file", args: { path: "D:\\backup.json", content: "{\"items\":[]}" } },
    ]);
  });

  it("imports data and refreshes items and db size", async () => {
    const calls: string[] = [];
    openMock.mockResolvedValue("D:\\backup.json");
    mockIPC((cmd) => {
      calls.push(cmd);
      if (cmd === "read_from_file") return "{\"items\":[]}";
      if (cmd === "get_items") return [];
      if (cmd === "get_db_size") return "1.0 KB";
      return null;
    });

    await useSettingsStore.getState().importData();

    expect(openMock).toHaveBeenCalled();
    expect(calls).toEqual(["read_from_file", "import_data", "get_items", "get_db_size"]);
    expect(useSettingsStore.getState().dbSize).toBe("1.0 KB");
  });

  it("notifies with issue count when a manual storage scan finds problems", async () => {
    useToastStore.setState({ toasts: [] });
    mockIPC((cmd) => {
      if (cmd === "get_storage_consistency_report") {
        return {
          missingFiles: [{ path: "attachments/a/missing.png", sizeBytes: 1, reason: "数据库记录存在，但附件文件不存在" }],
          orphanFiles: [],
          brokenReferences: [],
          scannedFiles: 1,
          storageBytes: 1,
        };
      }
      return null;
    });

    await useSettingsStore.getState().fetchStorageConsistency(true);

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0].type).toBe("info");
    expect(toasts[0].message).toContain("1");
    expect(useSettingsStore.getState().storageReport?.missingFiles).toHaveLength(1);
  });

  it("notifies with clean result when a manual storage scan finds no issues", async () => {
    useToastStore.setState({ toasts: [] });
    mockIPC((cmd) => {
      if (cmd === "get_storage_consistency_report") {
        return { missingFiles: [], orphanFiles: [], brokenReferences: [], scannedFiles: 0, storageBytes: 0 };
      }
      return null;
    });

    await useSettingsStore.getState().fetchStorageConsistency(true);

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0].type).toBe("success");
  });

  it("notifies with error when a manual storage scan fails", async () => {
    useToastStore.setState({ toasts: [] });
    mockIPC((cmd) => {
      if (cmd === "get_storage_consistency_report") throw new Error("scan failed");
      return null;
    });

    await useSettingsStore.getState().fetchStorageConsistency(true);

    const toasts = useToastStore.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0].type).toBe("error");
    expect(useSettingsStore.getState().storageReport).toBeNull();
  });

  it("stays silent for automatic storage scans", async () => {
    useToastStore.setState({ toasts: [] });
    mockIPC((cmd) => {
      if (cmd === "get_storage_consistency_report") {
        return { missingFiles: [], orphanFiles: [], brokenReferences: [], scannedFiles: 0, storageBytes: 0 };
      }
      return null;
    });

    await useSettingsStore.getState().fetchStorageConsistency();

    expect(useToastStore.getState().toasts).toHaveLength(0);
  });
});
