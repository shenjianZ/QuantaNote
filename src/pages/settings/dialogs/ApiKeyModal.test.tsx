import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen, within } from "@testing-library/react";
import { setup } from "../../../test/test-utils";
import { ApiKeyModal } from "./ApiKeyModal";

const api = vi.hoisted(() => ({ list: vi.fn(), add: vi.fn(), select: vi.fn(), remove: vi.fn() }));
vi.mock("../../../services/tauriCommands", () => ({
  listAiApiKeys: api.list, addAiApiKey: api.add, selectAiApiKey: api.select, deleteAiApiKey: api.remove,
}));

describe("API 密钥管理", () => {
  beforeEach(() => { vi.resetAllMocks(); });

  it("添加、切换和删除密钥并刷新状态", async () => {
    let keys = [{ id: "old", name: "原有密钥", active: true }];
    api.list.mockImplementation(async () => keys.map((key) => ({ ...key })));
    api.add.mockImplementation(async (name: string) => { keys = [{ ...keys[0], active: false }, { id: "new", name, active: true }]; });
    api.select.mockImplementation(async (id: string) => { keys = keys.map((key) => ({ ...key, active: key.id === id })); });
    api.remove.mockImplementation(async (id: string) => { keys = keys.filter((key) => key.id !== id); });
    vi.spyOn(window, "confirm").mockReturnValue(true);
    const changed = vi.fn().mockResolvedValue(undefined);
    const { user } = setup(<ApiKeyModal open onClose={() => {}} onChanged={changed} />);
    await screen.findByText("原有密钥");
    await user.type(screen.getByTestId("ai-api-key-name"), "备用");
    await user.type(screen.getByTestId("ai-summary-api-key"), "secret-value");
    await user.click(screen.getByTestId("ai-summary-save-key-btn"));
    await screen.findByText("备用");
    expect(api.add).toHaveBeenCalledWith("备用", "secret-value");
    expect(screen.getByTestId("ai-summary-api-key")).toHaveValue("");
    expect(screen.getByText("备用").closest("div")).toHaveTextContent("正在使用");
    const oldRow = screen.getByText("原有密钥").closest("div")!;
    await user.click(within(oldRow).getByText("切换使用"));
    expect(api.select).toHaveBeenCalledWith("old");
    const newRow = screen.getByText("备用").closest("div")!;
    await user.click(within(newRow).getByText("删除"));
    expect(api.remove).toHaveBeenCalledWith("new");
    expect(screen.queryByText("备用")).not.toBeInTheDocument();
    expect(changed).toHaveBeenCalledTimes(3);
  });

  it("凭据列表读取失败时显示错误并禁止添加", async () => {
    api.list.mockRejectedValue(new Error("凭据库不可用"));
    const { user } = setup(<ApiKeyModal open onClose={() => {}} onChanged={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("凭据库不可用");
    await user.type(screen.getByTestId("ai-summary-api-key"), "test");
    expect(screen.getByTestId("ai-summary-save-key-btn")).toBeDisabled();
  });
});
