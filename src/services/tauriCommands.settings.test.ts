import { describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, Channel: class {} }));

import { loadAllSettings, saveSettings } from "./tauriCommands";

describe("设置持久化顺序", () => {
    it("按调用顺序保存，读取等待先前的保存", async () => {
        invoke.mockReset();
        let finishFirst!: () => void;
        invoke.mockImplementationOnce(() => new Promise<void>((resolve) => { finishFirst = resolve; }));
        invoke.mockResolvedValueOnce(undefined).mockResolvedValueOnce({ key: "new" });

        const first = saveSettings({ key: "old" });
        const second = saveSettings({ key: "new" });
        const read = loadAllSettings();
        await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
        finishFirst();
        await Promise.all([first, second]);
        expect(await read).toEqual({ key: "new" });
        expect(invoke.mock.calls.map(([command]) => command)).toEqual(["save_settings", "save_settings", "load_all_settings"]);
        expect(invoke.mock.calls[1][1]).toEqual({ settings: { key: "new" } });
    });

    it("一次写入失败不会阻塞后续写入", async () => {
        invoke.mockReset();
        invoke.mockRejectedValueOnce(new Error("failed")).mockResolvedValueOnce(undefined);
        const first = saveSettings({ key: "old" });
        const second = saveSettings({ key: "new" });
        await expect(first).rejects.toThrow("failed");
        await expect(second).resolves.toBeUndefined();
        expect(invoke).toHaveBeenCalledTimes(2);
    });
});
