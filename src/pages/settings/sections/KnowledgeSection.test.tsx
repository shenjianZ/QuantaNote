import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { listen } from "@tauri-apps/api/event";
import { setup } from "../../../test/test-utils";
import { KnowledgeSection } from "./KnowledgeSection";
import { useToastStore } from "../../../stores/toastStore";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("../../../services/tauriCommands", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../services/tauriCommands")>();
  return {
    ...actual,
    getEmbeddingStatus: vi.fn().mockResolvedValue({
      modelDownloaded: true,
      runtimeReady: true,
      indexedItems: 1,
      chunkCount: 3,
      modelId: "bge-small-zh-v1.5",
      dim: 512,
    }),
    getEmbeddingIndexDetail: vi.fn().mockResolvedValue({
      items: [
        { item_id: "item-1", title: "未索引笔记", chunk_count: 0, last_indexed_at: "", rag_disabled: false },
        { item_id: "item-2", title: "已索引笔记", chunk_count: 3, last_indexed_at: "2026-11-28T00:00:00Z", rag_disabled: false },
        { item_id: "item-3", title: "排除笔记", chunk_count: 0, last_indexed_at: "", rag_disabled: true },
      ],
      indexed_count: 1,
      missing_count: 1,
      excluded_count: 1,
      total_chunks: 3,
    }),
    downloadEmbeddingModel: vi.fn(),
    cancelEmbeddingDownload: vi.fn(),
    importEmbeddingModelFromDir: vi.fn(),
    ensureEmbeddingIndex: vi.fn().mockResolvedValue({ indexed: 1, cancelled: false, failed: 0 }),
    rebuildEmbeddings: vi.fn(),
    cancelEmbeddingRebuild: vi.fn(),
    reindexItemEmbedding: vi.fn(),
  };
});

import {
  ensureEmbeddingIndex,
  getEmbeddingIndexDetail,
  getEmbeddingStatus,
  reindexItemEmbedding,
} from "../../../services/tauriCommands";

describe("KnowledgeSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("渲染统计行与检索参数", async () => {
    setup(<KnowledgeSection />);
    await screen.findByTestId("embedding-index-stats");
    const stats = screen.getByTestId("embedding-index-stats");
    expect(stats.textContent).toContain("已索引 1");
    expect(stats.textContent).toContain("未索引 1");
    expect(stats.textContent).toContain("已排除 1");
    expect(screen.getByTestId("embedding-status-text").textContent).toContain("已就绪");
    expect(screen.getByTestId("ai-rag-toggle")).toBeInTheDocument();
  });

  it("索引详情列表展开后未索引项有补建按钮并可触发", async () => {
    setup(<KnowledgeSection />);
    await screen.findByTestId("embedding-index-stats");
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));

    const missingItem = await screen.findByTestId("embedding-index-item-missing");
    expect(missingItem.textContent).toContain("未索引笔记");
    // 已索引项展示 chunk 数
    const indexedItem = screen.getByTestId("embedding-index-item");
    expect(indexedItem.textContent).toContain("已索引笔记");
    expect(indexedItem.textContent).toContain("3 块");

    // 单篇补建
    fireEvent.click(screen.getByTestId("embedding-backfill-item-1"));
    await vi.waitFor(() => expect(reindexItemEmbedding).toHaveBeenCalledWith("item-1"));

    // 补建全部缺失
    fireEvent.click(await screen.findByTestId("embedding-backfill-btn"));
    await vi.waitFor(() => expect(ensureEmbeddingIndex).toHaveBeenCalled());

    // 详情命令在挂载时已拉取
    expect(getEmbeddingIndexDetail).toHaveBeenCalled();
  });

  it("状态加载失败后可以重试", async () => {
    vi.mocked(getEmbeddingStatus).mockRejectedValueOnce(new Error("offline"));
    setup(<KnowledgeSection />);
    expect(await screen.findByText("加载失败，请重试")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "重新加载" }));
    await waitFor(() => expect(screen.getByTestId("embedding-status-text").textContent).toContain("已就绪"));
  });

  it("批量补建期间不允许重复启动，并显示取消入口", async () => {
    let finish!: (value: { indexed: number; cancelled: boolean; failed: number }) => void;
    vi.mocked(ensureEmbeddingIndex).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    setup(<KnowledgeSection />);
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));
    fireEvent.click(await screen.findByTestId("embedding-backfill-btn"));
    expect(screen.queryByTestId("embedding-backfill-btn")).not.toBeInTheDocument();
    expect(screen.getByTestId("embedding-cancel-btn")).toBeInTheDocument();
    finish({ indexed: 0, cancelled: true, failed: 0 });
    await screen.findByTestId("embedding-backfill-btn");
    expect(ensureEmbeddingIndex).toHaveBeenCalledTimes(1);
  });

  it("显示当前笔记的分块进度", async () => {
    setup(<KnowledgeSection />);
    await screen.findByText(/已索引 1/);
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));
    const listener = vi.mocked(listen).mock.calls[0][1] as (event: { payload: { phase: string; filename: string; current: number; total: number } }) => void;
    act(() => listener({ payload: { phase: "indexing", filename: "3/16", current: 0, total: 71 } }));
    expect(screen.getByTestId("embedding-progress")).toHaveTextContent("0/71 · 当前笔记分块 3/16");
  });

  it("索引操作在模态框内，关闭后可重新查看进行中的任务", async () => {
    let finish!: (value: { indexed: number; cancelled: boolean; failed: number }) => void;
    vi.mocked(ensureEmbeddingIndex).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    setup(<KnowledgeSection />);
    await screen.findByText(/已索引 1/);
    expect(screen.queryByTestId("embedding-rebuild-btn")).not.toBeInTheDocument();
    expect(screen.queryByTestId("embedding-backfill-btn")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));
    expect(screen.getByRole("dialog", { name: "索引详情" })).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("embedding-backfill-btn"));
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));
    expect(screen.getByTestId("embedding-cancel-btn")).toBeInTheDocument();
    finish({ indexed: 0, cancelled: true, failed: 0 });
    await screen.findByTestId("embedding-backfill-btn");
  });

  it("单篇补建失败时显示具体错误并恢复按钮", async () => {
    const toast = vi.spyOn(useToastStore.getState(), "addToast");
    vi.mocked(reindexItemEmbedding).mockRejectedValueOnce(new Error("模型推理失败"));
    setup(<KnowledgeSection />);
    await screen.findByText(/已索引 1/);
    fireEvent.click(screen.getByTestId("embedding-index-list-toggle"));
    fireEvent.click(screen.getByTestId("embedding-backfill-item-1"));
    await waitFor(() => expect(toast).toHaveBeenCalledWith("error", "模型推理失败"));
    expect(screen.getByRole("alert")).toHaveTextContent("模型推理失败");
    await waitFor(() => expect(screen.getByTestId("embedding-backfill-item-1")).not.toBeDisabled());
    toast.mockRestore();
  });
});
