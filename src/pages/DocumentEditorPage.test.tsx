import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, screen, waitFor, within } from "@testing-library/react";
import { setup } from "../test/test-utils";
import { DocumentEditorPage } from "./DocumentEditorPage";
import { useAppStore } from "../stores/appStore";
import { useItemStore } from "../stores/itemStore";
import { useSettingsStore } from "../stores/settingsStore";
import { useAttachmentStore } from "../stores/attachmentStore";
import { useTagStore } from "../stores/tagStore";
import { mockIPC } from "@tauri-apps/api/mocks";

const { scrollToHeadingMock, setValueMock, regenerateSummaryMock } = vi.hoisted(() => ({
  scrollToHeadingMock: vi.fn(),
  setValueMock: vi.fn(),
  regenerateSummaryMock: vi.fn(),
}));

vi.mock("../components/editor/VditorEditor", () => {
  const React = require("react");
  return {
    VditorEditor: React.forwardRef(({ initialValue, onChange, theme }, ref) => {
      React.useImperativeHandle(
        ref,
        () => ({
          getValue: () => initialValue,
          setValue: setValueMock,
          focus: () => {},
          saveSelection: () => {},
          scrollToHeading: scrollToHeadingMock,
          insertAttachment: () => {},
          openImagePicker: () => {},
        }),
        [initialValue],
      );
      return React.createElement("textarea", {
        "data-testid": "vditor",
        value: initialValue,
        onChange: (e: React.ChangeEvent<HTMLTextAreaElement>) => onChange?.(e.target.value),
        "data-theme": theme,
      });
    }),
  };
});

describe("DocumentEditorPage", () => {
  const onBackToPreview = vi.fn();
  const updateItemMock = vi.fn(async () => {});
  let mockedVersions: unknown[] = [];
  let mockedRestoredItem = {
    id: "item-1",
    title: "恢复后的标题",
    item_type: "note",
    content: "恢复后的内容",
    summary: "恢复后的摘要",
    summary_mode: "auto",
    pinned: false,
    favorite: false,
    encrypted: false,
    created_at: "2026-01-01",
    updated_at: "2026-01-02",
  };
  let setItemTagsArgs: unknown = null;
  let aiTagSuggestionCalls = 0;
  let relatedSearchCalls = 0;

  beforeEach(() => {
    vi.clearAllMocks();
    vi.useRealTimers();
    mockedVersions = [];
    mockedRestoredItem = {
      id: "item-1",
      title: "恢复后的标题",
      item_type: "note",
      content: "恢复后的内容",
      summary: "恢复后的摘要",
      summary_mode: "auto",
      pinned: false,
      favorite: false,
      encrypted: false,
      created_at: "2026-01-01",
      updated_at: "2026-01-02",
    };
    setItemTagsArgs = null;
    aiTagSuggestionCalls = 0;
    relatedSearchCalls = 0;

    useAppStore.setState({ selectedItemId: "item-1", theme: "light" });
    useItemStore.setState({
      selectedItem: {
        id: "item-1",
        title: "测试文档",
        item_type: "note",
        content: "初始内容",
        summary: "初始摘要",
        summary_mode: "auto",
        pinned: false,
        favorite: false,
        encrypted: false,
        created_at: "2026-01-01",
        updated_at: "2026-01-01",
      },
      getItem: vi.fn(async () => {}),
      updateItem: updateItemMock,
      regenerateSummary: regenerateSummaryMock,
    });
    useSettingsStore.setState((state) => ({
      settings: {
        ...state.settings,
        contentWidthProgress: 0,
        showDocumentOutline: true,
        editorSidebarTab: "outline",
      },
    }));
    useAttachmentStore.setState({ attachments: [], loading: false, error: null });
    useTagStore.setState({ itemTags: [], fetchItemTags: vi.fn(async () => {}) });

    mockIPC((cmd, args) => {
      if (cmd === "get_versions") return mockedVersions;
      if (cmd === "get_attachments") return [];
      if (cmd === "create_version") return { id: "ver-1", version_number: 1, content: "c", name: "v1", description: "", created_at: new Date().toISOString() };
      if (cmd === "restore_version") return mockedRestoredItem;
      if (cmd === "generate_ai_summary") return "AI 生成的摘要";
      if (cmd === "generate_ai_tag_suggestions") {
        aiTagSuggestionCalls += 1;
        return ["rust", "tauri"];
      }
      if (cmd === "list_ai_chat_sessions") {
        return [
          { id: "sess-1", itemId: args?.itemId ?? "item-1", title: "测试会话", model: "", systemPrompt: "", temperature: null, createdAt: "2026-01-01T00:00:00Z", updatedAt: "2026-01-01T00:00:00Z" },
        ];
      }
      if (cmd === "get_ai_chat_messages") {
        return [
          { id: "chat-1", itemId: "item-1", sessionId: String(args?.sessionId ?? ""), role: "user", content: "已有问题", createdAt: "2026-01-01T00:00:00Z" },
          { id: "chat-2", itemId: "item-1", sessionId: String(args?.sessionId ?? ""), role: "assistant", content: "已有回答", createdAt: "2026-01-01T00:00:01Z" },
        ];
      }
      if (cmd === "get_ai_chat_summary") {
        return { sessionId: String(args?.sessionId ?? ""), summary: "", summarizedUntil: "" };
      }
      if (cmd === "search_items") {
        relatedSearchCalls += 1;
        return {
          results: [{
            id: "item-2",
            title: "相关笔记",
            item_type: "note",
            summary: "相关摘要",
          }],
          total: 1,
        };
      }
      if (cmd === "set_item_tags") {
        setItemTagsArgs = args;
        return null;
      }
      return null;
    });
  });

  it("loads title from selectedItem", () => {
    setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    const input = screen.getByPlaceholderText("文档标题") as HTMLInputElement;
    expect(input.value).toBe("测试文档");
  });

  it("loads summary from selectedItem", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    const input = screen.getByPlaceholderText("摘要") as HTMLTextAreaElement;
    expect(input.value).toBe("初始摘要");
  });

  it("keeps the summary textarea elastic inside its sidebar tab", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    const input = screen.getByPlaceholderText("摘要");

    expect(input).toHaveClass("min-h-24", "flex-1", "resize-none");
  });

  it("refreshes same-id selectedItem updates", async () => {
    setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);

    act(() => {
      const current = useItemStore.getState().selectedItem;
      if (!current) throw new Error("selectedItem is missing");
      useItemStore.setState({
        selectedItem: {
          ...current,
          title: "服务端最新标题",
          content: "服务端最新内容",
        },
      });
    });

    await waitFor(() => {
      expect((screen.getByTestId("doc-title-input") as HTMLInputElement).value).toBe("服务端最新标题");
      expect((screen.getByTestId("vditor") as HTMLTextAreaElement).value).toBe("服务端最新内容");
    });
  });

  it("shows saved status initially", () => {
    setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    expect(screen.getByText("已保存")).toBeInTheDocument();
  });

  it("shows the shared content width control", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    expect(screen.getByTestId("document-editor-content-width-control")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "调整内容宽度" }));
    await user.click(screen.getByTestId("document-editor-content-width-control-preset-immersive"));
    expect(useSettingsStore.getState().settings.contentWidthProgress).toBe(50);
  });

  it("places the title beside preview, moves summary to the sidebar, and toggles the outline", async () => {
    const current = useItemStore.getState().selectedItem;
    if (!current) throw new Error("selectedItem is missing");
    useItemStore.setState({
      selectedItem: {
        ...current,
        content: "# 一级标题\n\n## 二级标题",
      },
    });

    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    const toolbar = screen.getByTestId("document-editor-toolbar");
    expect(toolbar).toContainElement(screen.getByTestId("doc-title-input"));
    expect(toolbar).not.toHaveTextContent("字");
    expect(screen.getByTestId("editor-dock")).toBeInTheDocument();
    expect(screen.getByTestId("editor-sidebar-tab-outline")).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByTestId("document-outline-item-1")).toHaveTextContent("二级标题");

    await user.click(screen.getByTestId("document-outline-item-1"));
    expect(scrollToHeadingMock).toHaveBeenCalledWith(1);

    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    expect(screen.getByPlaceholderText("摘要")).toBeInTheDocument();
    expect(useSettingsStore.getState().settings.editorSidebarTab).toBe("summary");
    expect(screen.queryByTestId("document-outline-item-1")).not.toBeInTheDocument();

    await user.click(screen.getByTestId("document-outline-toggle"));
    expect(screen.queryByTestId("editor-dock")).not.toBeInTheDocument();
    expect(useSettingsStore.getState().settings.showDocumentOutline).toBe(false);

    await user.click(screen.getByTestId("document-outline-toggle"));
    expect(await screen.findByTestId("editor-dock")).toBeInTheDocument();
  });

  it("shows saving status after edit", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);

    const input = screen.getByPlaceholderText("文档标题");
    await user.clear(input);
    await user.type(input, "新标题");

    expect(screen.getByText("保存中...")).toBeInTheDocument();
  });

  it("flushes the latest debounced edit before returning to the reader", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    const input = screen.getByPlaceholderText("文档标题");
    await user.clear(input);
    await user.type(input, "快速返回前的标题");

    await user.click(screen.getByTestId("doc-back-btn"));

    await waitFor(() => expect(onBackToPreview).toHaveBeenCalledTimes(1));
    expect(updateItemMock).toHaveBeenLastCalledWith("item-1", {
      title: "快速返回前的标题",
      summary: "初始摘要",
      content: "初始内容",
      summaryMode: "auto",
    });
  });

  it("exposes the attachment manager from the editor toolbar", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("doc-attachments-btn"));
    expect(screen.getByText("管理附件")).toBeInTheDocument();
    expect(screen.getByTestId("attachment-add-btn")).toBeInTheDocument();
  });

  it("auto-saves summary edits", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    const input = screen.getByPlaceholderText("摘要");

    await user.clear(input);
    await user.type(input, "新的摘要");

    await waitFor(
      () => expect(updateItemMock).toHaveBeenLastCalledWith("item-1", {
        title: "测试文档",
        summary: "新的摘要",
        content: "初始内容",
        summaryMode: "manual",
      }),
      { timeout: 1500 },
    );
  });

  it("persists summary mode and regenerates the summary", async () => {
    regenerateSummaryMock.mockResolvedValue({
      ...mockedRestoredItem,
      title: "测试文档",
      summary: "自动生成摘要",
      summary_mode: "auto",
    });
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    const modeSelect = screen.getByTestId("doc-summary-mode-select");

    await user.click(within(modeSelect).getByRole("button"));
    await user.click(screen.getByRole("button", { name: "手动摘要" }));
    await waitFor(() => expect(updateItemMock).toHaveBeenLastCalledWith("item-1", {
      title: "测试文档",
      summary: "初始摘要",
      content: "初始内容",
      summaryMode: "manual",
    }));
    expect(screen.getByTestId("doc-summary-mode-badge")).toHaveTextContent("手动摘要");

    await user.click(screen.getByTestId("doc-summary-regenerate-btn"));
    await waitFor(() => expect(regenerateSummaryMock).toHaveBeenCalledWith("item-1"));
    expect(screen.getByTestId("doc-summary-input")).toHaveValue("自动生成摘要");
    expect(screen.getByTestId("doc-summary-mode-badge")).toHaveTextContent("自动摘要");
  });

  it("generates an AI summary only after an explicit click and saves it manually", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));

    await user.click(screen.getByTestId("doc-ai-summary-btn"));
    await waitFor(() => expect(screen.getByTestId("doc-summary-input")).toHaveValue("AI 生成的摘要"));

    expect(updateItemMock).toHaveBeenLastCalledWith("item-1", {
      title: "测试文档",
      summary: "AI 生成的摘要",
      content: "初始内容",
      summaryMode: "manual",
    });
    expect(screen.getByTestId("doc-summary-mode-badge")).toHaveTextContent("手动摘要");
  });

  it("previews AI tag suggestions and applies only the selected additions", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-tags"));

    expect(aiTagSuggestionCalls).toBe(0);
    await user.click(screen.getByTestId("doc-ai-tags-btn"));
    await waitFor(() => expect(screen.getByTestId("ai-tag-suggestions-modal")).toBeInTheDocument());
    expect(aiTagSuggestionCalls).toBe(1);
    expect(screen.getByText("#rust")).toBeInTheDocument();
    expect(screen.getByText("#tauri")).toBeInTheDocument();

    await user.click(screen.getByTestId("ai-tag-suggestion-1"));
    await user.click(screen.getByTestId("ai-tag-apply-btn"));

    await waitFor(() => expect(screen.queryByTestId("ai-tag-suggestions-modal")).not.toBeInTheDocument());
    expect(setItemTagsArgs).toEqual({ itemId: "item-1", tagNames: ["rust"] });
  });

  it("shows the AI chat dock panel with persisted history and finds related notes locally", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-chat"));

    // 历史消息从数据库加载（get_ai_chat_messages）
    expect(await screen.findByTestId("doc-ai-chat-user-message", {}, { timeout: 10000 })).toHaveTextContent("已有问题");
    expect(screen.getAllByTestId("doc-ai-chat-assistant-message").length).toBeGreaterThan(0);

    // 相关笔记为本地检索，不触发 AI
    expect(relatedSearchCalls).toBe(0);
    await user.click(screen.getByTestId("doc-ai-chat-related-btn"));
    await waitFor(() => expect(screen.getAllByTestId("doc-ai-chat-related-note").length).toBeGreaterThan(0));
    expect(relatedSearchCalls).toBeGreaterThan(0);
  });

  it("creates version on save version click", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    const button = await screen.findByTitle("保存为新版本");
    await user.click(button);
    expect(screen.getByText(/版本 \(1\)/)).toBeInTheDocument();
  });

  it("restores a version and refreshes editor state and version list", async () => {
    mockedVersions = [{
      id: "ver-history",
      item_id: "item-1",
      version_number: 1,
      content: "历史内容",
      change_summary: "初始版本",
      name: "初始版本",
      description: "",
      created_at: "2026-01-01",
    }];
    mockedRestoredItem = {
      ...mockedRestoredItem,
      title: "历史标题",
      content: "历史内容",
      summary: "历史摘要",
    };

    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByTestId("editor-sidebar-tab-summary"));
    await user.click(screen.getByTestId("doc-version-toggle"));
    await user.click(await screen.findByTestId("version-panel-view-btn"));
    await user.click(await screen.findByTestId("version-restore-btn", {}, { timeout: 10000 }));
    await user.click(screen.getByTestId("version-restore-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("vditor")).toHaveValue("历史内容");
      expect(screen.getByTestId("doc-title-input")).toHaveValue("历史标题");
      expect(screen.getByTestId("doc-summary-input")).toHaveValue("历史摘要");
      expect(screen.getByText(/版本 \(1\)/)).toBeInTheDocument();
    });
    expect(setValueMock).toHaveBeenCalledWith("历史内容");
    expect(screen.getByText("已保存")).toBeInTheDocument();
  });

  it("disables save version when current content matches latest version", async () => {
    mockedVersions = [{
      id: "ver-latest",
      item_id: "item-1",
      version_number: 1,
      content: "初始内容",
      change_summary: "初始版本",
      name: "v1",
      description: "",
      created_at: "2026-01-01",
    }];

    setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);

    const button = await screen.findByTitle("当前内容与最新版本一致");
    expect(button).toBeDisabled();
  });

  it("enables save version after content differs from latest version", async () => {
    mockedVersions = [{
      id: "ver-latest",
      item_id: "item-1",
      version_number: 1,
      content: "初始内容",
      change_summary: "初始版本",
      name: "v1",
      description: "",
      created_at: "2026-01-01",
    }];

    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    const editor = await screen.findByTestId("vditor");

    await user.clear(editor);
    await user.type(editor, "改动后的内容");

    expect(screen.getByTitle("保存为新版本")).toBeEnabled();
  });

  it("toggles favorite on star click", async () => {
    const { user } = setup(<DocumentEditorPage onBackToPreview={onBackToPreview} />);
    await user.click(screen.getByRole("switch", { name: "收藏" }));
    expect(updateItemMock).toHaveBeenCalledWith("item-1", { favorite: true });
  });
});
