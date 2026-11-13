import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { setup } from "../../test/test-utils";
import { ExportMenu } from "./ExportMenu";

vi.mock("../../utils/noteExport", () => ({
  exportNoteAsMarkdown: vi.fn().mockResolvedValue(true),
  exportNoteAsHtml: vi.fn().mockResolvedValue(true),
  exportNoteAsImage: vi.fn().mockResolvedValue(true),
  exportNoteAsPdf: vi.fn().mockResolvedValue(true),
}));

import { exportNoteAsHtml, exportNoteAsMarkdown, exportNoteAsImage, exportNoteAsPdf } from "../../utils/noteExport";

describe("ExportMenu", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("初始不显示菜单，点击按钮展开三个导出选项", () => {
    setup(<ExportMenu itemId="item-1" title="测试笔记" content="正文" />);
    fireEvent.click(screen.getByTestId("doc-export-btn"));
    expect(screen.getByTestId("doc-export-dropdown")).toBeInTheDocument();
    expect(screen.getByTestId("doc-export-md-btn")).toBeInTheDocument();
    expect(screen.getByTestId("doc-export-html-btn")).toBeInTheDocument();
    expect(screen.getByTestId("doc-export-image-btn")).toBeInTheDocument();
    expect(screen.getByTestId("doc-export-pdf-btn")).toBeInTheDocument();
  });

  it("点击菜单项触发对应导出函数", async () => {
    setup(<ExportMenu itemId="item-1" title="测试笔记" content="正文" />);
    const openMenu = async () => {
      await waitFor(() => expect(screen.getByTestId("doc-export-btn")).not.toBeDisabled());
      fireEvent.click(screen.getByTestId("doc-export-btn"));
    };

    await openMenu();
    fireEvent.click(screen.getByTestId("doc-export-md-btn"));
    expect(exportNoteAsMarkdown).toHaveBeenCalledTimes(1);

    await openMenu();
    fireEvent.click(screen.getByTestId("doc-export-html-btn"));
    expect(exportNoteAsHtml).toHaveBeenCalledTimes(1);

    await openMenu();
    fireEvent.click(screen.getByTestId("doc-export-image-btn"));
    expect(exportNoteAsImage).toHaveBeenCalledTimes(1);

    await openMenu();
    fireEvent.click(screen.getByTestId("doc-export-pdf-btn"));
    expect(exportNoteAsPdf).toHaveBeenCalledTimes(1);
  });

  it("Escape 键关闭菜单", () => {
    setup(<ExportMenu title="测试笔记" content="正文" />);
    fireEvent.click(screen.getByTestId("doc-export-btn"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("doc-export-dropdown")).not.toBeInTheDocument();
  });
});
