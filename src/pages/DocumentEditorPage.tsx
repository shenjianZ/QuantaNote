import { lazy, Suspense, useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowLeft, Clock, Loader2, Paperclip, Save, Star } from "lucide-react";
import { useAppStore } from "../stores/appStore";
import { useItemStore } from "../stores/itemStore";
import { getVditorLang } from "../utils/vditorConfig";
import { useToastStore } from "../stores/toastStore";
import { VersionPanel, type VersionDto } from "../components/editor/VersionPanel";
import { DocumentOutline, DocumentOutlineToggle } from "../components/editor/DocumentOutline";
import { EditorDock } from "../components/dock/EditorDock";
import type { VditorEditorHandle } from "../components/editor/VditorEditor";
import { ContentWidthControl } from "../components/common/ContentWidthControl";
import { generateAiSummary, generateAiTagSuggestions, getVersions, createVersion, updateVersion, restoreVersion, deleteVersion, setItemTags, reindexItemEmbedding, type ItemDto, type SummaryMode } from "../services/tauriCommands";
import { useSettingsStore } from "../stores/settingsStore";
import { useResponsiveContentWidth } from "../hooks/useResponsiveContentWidth";
import { CONTENT_WIDTH_EDITOR_BASE, getDockReservedWidth } from "../utils/contentWidth";
import { parseMarkdownOutline } from "../utils/markdownOutline";
import { useAttachmentStore, type AttachmentDto } from "../stores/attachmentStore";
import { AttachmentManagerModal } from "../components/common/AttachmentManagerModal";
import { ExportMenu } from "../components/editor/ExportMenu";
import { isImageAttachment, removeAttachmentReferences } from "../utils/markdownAttachments";
import { getAppCommandId, APP_COMMAND_EVENT } from "../utils/appCommands";
import { copyTextToSystemClipboard } from "../utils/clipboard";
import { NotePropertiesPanel } from "../components/editor/NotePropertiesPanel";
import { TagsSection } from "../components/editor/TagsSection";
import { SummarySection } from "../components/editor/SummarySection";
import { AiTagSuggestionsModal } from "../components/editor/AiTagSuggestionsModal";
import { TagPickerModal } from "../components/common/TagPickerModal";
import { TagManagerModal } from "../components/common/TagManagerModal";
import { parseNoteProperties, updateNoteProperties, type NotePropertyUpdates } from "../utils/frontmatter";
import { useTagStore } from "../stores/tagStore";

const VditorEditor = lazy(() => import("../components/editor/VditorEditor").then((m) => ({ default: m.VditorEditor })));
const AiChatPanel = lazy(() => import("../components/dock/AiChatPanel").then((module) => ({ default: module.AiChatPanel })));

function resolveTheme(mode: string): "dark" | "light" {
  if (mode === "light" || mode === "dark") return mode;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function formatNowAsName() {
  const now = new Date();
  const pad = (n: number) => n.toString().padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())} ${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
}

function normalizeForVersionCompare(value: string | undefined) {
  return (value ?? "").trimEnd();
}

interface DocumentEditorPageProps {
  onBackToPreview: () => void | Promise<void>;
  onModalStateChange?: (modalOpen: boolean) => void;
}

type ItemEcho = {
  id: string;
  fields: Record<string, string | boolean>;
};

export function DocumentEditorPage({ onBackToPreview, onModalStateChange }: DocumentEditorPageProps) {
  const { t } = useTranslation(["document", "common"]);
  const selectedItemId = useAppStore((s) => s.selectedItemId);
  const selectedItemIdRef = useRef(selectedItemId);
  selectedItemIdRef.current = selectedItemId;
  const theme = useAppStore((s) => s.theme);
  const contentWidthProgress = useSettingsStore((s) => s.settings.contentWidthProgress);
  const showDocumentOutline = useSettingsStore((s) => s.settings.showDocumentOutline);
  const dockPanelWidth = useSettingsStore((s) => s.settings.dockPanelWidth);
  const updateSetting = useSettingsStore((s) => s.updateSetting);
  const editorWidth = useResponsiveContentWidth<HTMLDivElement>({
    baseWidth: CONTENT_WIDTH_EDITOR_BASE,
    progress: contentWidthProgress,
  });
  const selectedItem = useItemStore((s) => s.selectedItem);
  const getItem = useItemStore((s) => s.getItem);
  const updateItem = useItemStore((s) => s.updateItem);
  const regenerateSummary = useItemStore((s) => s.regenerateSummary);
  const attachments = useAttachmentStore((s) => s.attachments);
  const fetchAttachments = useAttachmentStore((s) => s.fetchAttachments);
  const addAttachment = useAttachmentStore((s) => s.addAttachment);
  const addAttachmentData = useAttachmentStore((s) => s.addAttachmentData);
  const deleteAttachment = useAttachmentStore((s) => s.deleteAttachment);
  const itemTags = useTagStore((s) => s.itemTags);
  const fetchItemTags = useTagStore((s) => s.fetchItemTags);
  const fetchItemTagsRef = useRef(fetchItemTags);
  fetchItemTagsRef.current = fetchItemTags;

  const [title, setTitle] = useState("");
  const [summary, setSummary] = useState("");
  const [summaryMode, setSummaryMode] = useState<SummaryMode>("auto");
  const [content, setContent] = useState("");
  const [saved, setSaved] = useState(true);
  const [versions, setVersions] = useState<VersionDto[]>([]);
  const [versionsLoaded, setVersionsLoaded] = useState(false);
  const [isFavorite, setIsFavorite] = useState(false);
  const [versionPanelOpen, setVersionPanelOpen] = useState(false);
  const [attachmentModalOpen, setAttachmentModalOpen] = useState(false);
  const [aiGenerating, setAiGenerating] = useState(false);
  const [aiTagGenerating, setAiTagGenerating] = useState(false);
  const [aiTagApplying, setAiTagApplying] = useState(false);
  const [aiTagSuggestions, setAiTagSuggestions] = useState<string[]>([]);
  const [selectedAiTags, setSelectedAiTags] = useState<string[]>([]);
  const [aiTagModalOpen, setAiTagModalOpen] = useState(false);
  const [tagPickerOpen, setTagPickerOpen] = useState(false);
  const [tagManagerOpen, setTagManagerOpen] = useState(false);
  const [activeHeadingIndex, setActiveHeadingIndex] = useState(-1);
  const editorRef = useRef<VditorEditorHandle>(null);
  const editorViewportRef = useRef<HTMLDivElement>(null);
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  // 仅忽略当前页面自己触发的 store 回声；同 ID 的 getItem/同步刷新仍需回填表单。
  const pendingItemEchoesRef = useRef<ItemEcho[]>([]);
  const latestTitle = useRef(title);
  const latestSummary = useRef(summary);
  const latestSummaryMode = useRef<SummaryMode>("auto");
  const latestContent = useRef(content);
  const saveRevisionRef = useRef(0);
  const saveQueueRef = useRef<Promise<boolean>>(Promise.resolve(true));
  const savePromiseRef = useRef<Promise<boolean> | null>(null);
  const activeHeadingUpdateRef = useRef<(() => void) | null>(null);
  const deferredContent = useDeferredValue(content);
  const outline = useMemo(() => parseMarkdownOutline(deferredContent), [deferredContent]);
  const properties = useMemo(() => parseNoteProperties(content), [content]);

  useEffect(() => {
    const viewport = editorViewportRef.current;
    if (!viewport) return;

    const updateActiveHeading = () => {
      const headings = Array.from(viewport.querySelectorAll<HTMLElement>(
        ".vditor-ir h1, .vditor-ir h2, .vditor-ir h3, .vditor-ir h4, .vditor-ir h5, .vditor-ir h6",
      ));
      if (headings.length === 0) {
        setActiveHeadingIndex((current) => current === -1 ? current : -1);
        return;
      }

      const threshold = Math.min(window.innerHeight * 0.28, 220);
      let nextIndex = 0;
      headings.forEach((heading, index) => {
        if (heading.getBoundingClientRect().top <= threshold) nextIndex = index;
      });
      setActiveHeadingIndex((current) => current === nextIndex ? current : nextIndex);
    };

    let updateTimer: number | null = null;
    const scheduleActiveHeadingUpdate = () => {
      if (updateTimer !== null) return;
      updateTimer = window.setTimeout(() => {
        updateTimer = null;
        updateActiveHeading();
      }, 0);
    };

    activeHeadingUpdateRef.current = scheduleActiveHeadingUpdate;
    const initialUpdate = window.setTimeout(scheduleActiveHeadingUpdate, 80);
    viewport.addEventListener("scroll", scheduleActiveHeadingUpdate, true);
    window.addEventListener("scroll", scheduleActiveHeadingUpdate, true);
    window.addEventListener("resize", scheduleActiveHeadingUpdate);
    return () => {
      window.clearTimeout(initialUpdate);
      if (updateTimer !== null) window.clearTimeout(updateTimer);
      viewport.removeEventListener("scroll", scheduleActiveHeadingUpdate, true);
      window.removeEventListener("scroll", scheduleActiveHeadingUpdate, true);
      window.removeEventListener("resize", scheduleActiveHeadingUpdate);
      if (activeHeadingUpdateRef.current === scheduleActiveHeadingUpdate) {
        activeHeadingUpdateRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    activeHeadingUpdateRef.current?.();
  }, [deferredContent]);

  function queueItemEcho(id: string, fields: ItemEcho["fields"]) {
    const echo = { id, fields };
    pendingItemEchoesRef.current.push(echo);
    return echo;
  }

  function removeItemEcho(echo: ItemEcho) {
    const index = pendingItemEchoesRef.current.indexOf(echo);
    if (index >= 0) pendingItemEchoesRef.current.splice(index, 1);
  }

  useEffect(() => { latestTitle.current = title; }, [title]);
  useEffect(() => { latestSummary.current = summary; }, [summary]);
  useEffect(() => { latestSummaryMode.current = summaryMode; }, [summaryMode]);
  useEffect(() => { latestContent.current = content; }, [content]);

  // 通知父组件版本面板状态变化
  useEffect(() => {
    onModalStateChange?.(versionPanelOpen || attachmentModalOpen || aiTagModalOpen || tagPickerOpen || tagManagerOpen);
    return () => { onModalStateChange?.(false); };
  }, [versionPanelOpen, attachmentModalOpen, aiTagModalOpen, tagPickerOpen, tagManagerOpen, onModalStateChange]);

  // 组件卸载时清理防抖定时器
  useEffect(() => {
    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current);
    };
  }, []);

  useEffect(() => {
    if (!selectedItemId) return;
    setVersionsLoaded(false);
    getItem(selectedItemId).catch(() => {});
    getVersions(selectedItemId)
      .then((v) => setVersions(v as VersionDto[]))
      .catch(() => setVersions([]))
      .finally(() => setVersionsLoaded(true));
  }, [selectedItemId, getItem]);

  useEffect(() => {
    if (!selectedItemId) return;
    fetchAttachments(selectedItemId).catch(() => {});
    setAttachmentModalOpen(false);
  }, [selectedItemId, fetchAttachments]);

  useEffect(() => {
    if (!selectedItemId) return;
    fetchItemTagsRef.current(selectedItemId).catch(() => {});
    setAiTagModalOpen(false);
    setTagPickerOpen(false);
    setTagManagerOpen(false);
    setAiTagSuggestions([]);
    setSelectedAiTags([]);
    // fetchItemTags 经 ref 调用而非入依赖：避免其引用抖动把本 effect 误判为
    // "切换笔记"，从而清空用户正在输入的 AI 问答内容。
  }, [selectedItemId]);

  useEffect(() => {
    if (!selectedItem) return;
    const echoIndex = pendingItemEchoesRef.current.findIndex((echo) =>
      echo.id === selectedItem.id
      && Object.entries(echo.fields).every(([key, value]) => selectedItem[key as keyof typeof selectedItem] === value),
    );
    if (echoIndex >= 0) {
      pendingItemEchoesRef.current.splice(echoIndex, 1);
      return;
    }
    setTitle(selectedItem.title);
    setSummary(selectedItem.summary || "");
    setSummaryMode(selectedItem.summary_mode === "manual" ? "manual" : "auto");
    setContent(selectedItem.content || "");
    latestTitle.current = selectedItem.title;
    latestSummary.current = selectedItem.summary || "";
    latestSummaryMode.current = selectedItem.summary_mode === "manual" ? "manual" : "auto";
    latestContent.current = selectedItem.content || "";
    setIsFavorite(selectedItem.favorite);
    setSaved(true);
  }, [selectedItem]);

  const save = useCallback(async (newTitle: string, newSummary: string, newContent: string, revision: number, newSummaryMode?: SummaryMode): Promise<boolean> => {
    const itemId = selectedItemId;
    if (!itemId) return false;
    const resolvedSummaryMode = newSummaryMode ?? latestSummaryMode.current;
    const isCurrentSave = () => selectedItemIdRef.current === itemId
      && saveRevisionRef.current === revision
      && latestTitle.current === newTitle
      && latestSummary.current === newSummary
      && latestContent.current === newContent
      && latestSummaryMode.current === resolvedSummaryMode;
    const echo = queueItemEcho(itemId, {
      title: newTitle,
      summary: newSummary,
      content: newContent,
      summary_mode: resolvedSummaryMode,
    });
    try {
      const updates: Record<string, unknown> = {
        title: newTitle,
        summary: newSummary,
        content: newContent,
        summaryMode: resolvedSummaryMode,
      };
      await updateItem(itemId, updates);
      if (isCurrentSave()) setSaved(true);
      // 全库问答开启时后台刷新该篇向量索引（fire-and-forget，不阻塞保存）
      if (useSettingsStore.getState().settings.aiRagEnabled) {
        void reindexItemEmbedding(itemId).catch(() => {});
      }
      return true;
    } catch (e) {
      removeItemEcho(echo);
      console.error("Save failed:", e);
      if (isCurrentSave()) {
        setSaved(false);
        useToastStore.getState().addToast("error", t("common:toast.saveFailed"));
      }
      return false;
    }
  }, [selectedItemId, updateItem, t]);

  const triggerSave = useCallback((newTitle: string, newSummary: string, newContent: string, newSummaryMode?: SummaryMode) => {
    const revision = ++saveRevisionRef.current;
    setSaved(false);
    const promise = saveQueueRef.current
      .catch(() => false)
      .then(() => save(newTitle, newSummary, newContent, revision, newSummaryMode));
    saveQueueRef.current = promise.catch(() => false);
    savePromiseRef.current = promise;
    void promise.then(
      () => { if (savePromiseRef.current === promise) savePromiseRef.current = null; },
      () => { if (savePromiseRef.current === promise) savePromiseRef.current = null; },
    );
    return promise;
  }, [save]);

  const scheduleSave = useCallback((newTitle: string, newSummary: string, newContent: string) => {
    saveRevisionRef.current += 1;
    setSaved(false);
    if (debounceRef.current) clearTimeout(debounceRef.current);
    debounceRef.current = setTimeout(() => {
      debounceRef.current = null;
      void triggerSave(newTitle, newSummary, newContent);
    }, 1000);
  }, [triggerSave]);

  const flushSave = useCallback(async () => {
    while (true) {
      if (debounceRef.current) {
        clearTimeout(debounceRef.current);
        debounceRef.current = null;
      }
      const revisionBeforeSave = saveRevisionRef.current;
      const previousSave = savePromiseRef.current;
      const latestSave = triggerSave(latestTitle.current, latestSummary.current, latestContent.current);
      const [latestResult] = await Promise.all([
        latestSave,
        previousSave && previousSave !== latestSave ? previousSave : Promise.resolve(true),
      ]);
      if (!latestResult) return false;
      if (debounceRef.current) {
        clearTimeout(debounceRef.current);
        debounceRef.current = null;
      }
      if (saveRevisionRef.current === revisionBeforeSave + 1) return true;
    }
  }, [triggerSave]);

  function handleTitleChange(value: string) {
    latestTitle.current = value;
    setTitle(value);
    scheduleSave(value, latestSummary.current, latestContent.current);
  }

  function handleSummaryChange(value: string) {
    latestSummary.current = value;
    setSummary(value);
    latestSummaryMode.current = "manual";
    setSummaryMode("manual");
    scheduleSave(latestTitle.current, value, latestContent.current);
  }

  function handleSummaryModeChange(value: string) {
    const nextMode = value as SummaryMode;
    if (nextMode !== "auto" && nextMode !== "manual") return;
    latestSummaryMode.current = nextMode;
    setSummaryMode(nextMode);
    void triggerSave(latestTitle.current, latestSummary.current, latestContent.current, nextMode);
  }

  const handleContentChange = useCallback((value: string) => {
    latestContent.current = value;
    setContent(value);
    scheduleSave(latestTitle.current, latestSummary.current, value);
  }, [scheduleSave]);

  const handlePropertiesChange = useCallback((updates: NotePropertyUpdates) => {
    const nextContent = updateNoteProperties(latestContent.current, updates);
    if (nextContent === latestContent.current) return;
    latestContent.current = nextContent;
    setContent(nextContent);
    editorRef.current?.setValue(nextContent);
    scheduleSave(latestTitle.current, latestSummary.current, nextContent);
  }, [scheduleSave]);

  async function handleRegenerateSummary() {
    const itemId = selectedItemId;
    if (!itemId || !(await flushSave()) || selectedItemIdRef.current !== itemId) return;
    const sourceRevision = saveRevisionRef.current;
    const sourceTitle = latestTitle.current;
    const sourceContent = latestContent.current;
    const echo = queueItemEcho(itemId, { title: sourceTitle, content: sourceContent });
    setSaved(false);
    try {
      const updated = await regenerateSummary(itemId);
      if (selectedItemIdRef.current !== itemId) {
        removeItemEcho(echo);
        return;
      }
      if (
        saveRevisionRef.current !== sourceRevision
        || latestTitle.current !== sourceTitle
        || latestContent.current !== sourceContent
      ) {
        removeItemEcho(echo);
        const saveResult = await triggerSave(
          latestTitle.current,
          latestSummary.current,
          latestContent.current,
          latestSummaryMode.current,
        );
        if (saveResult) useToastStore.getState().addToast("info", t("document:aiResultStale"));
        return;
      }
      setTitle(updated.title);
      setSummary(updated.summary || "");
      setSummaryMode(updated.summary_mode === "manual" ? "manual" : "auto");
      latestTitle.current = updated.title;
      latestSummary.current = updated.summary || "";
      latestSummaryMode.current = updated.summary_mode === "manual" ? "manual" : "auto";
      setSaved(true);
      useToastStore.getState().addToast("success", t("document:summaryRegenerated"));
    } catch (e) {
      removeItemEcho(echo);
      console.error("Regenerate summary failed:", e);
      if (
        selectedItemIdRef.current === itemId
        && saveRevisionRef.current === sourceRevision
        && latestTitle.current === sourceTitle
        && latestContent.current === sourceContent
      ) setSaved(true);
      useToastStore.getState().addToast("error", t("common:toast.itemUpdateFailed"));
    }
  }

  async function handleGenerateAiSummary() {
    if (aiGenerating || !selectedItemId) return;
    if (!latestTitle.current.trim() && !latestContent.current.trim()) {
      useToastStore.getState().addToast("error", t("document:aiSummaryEmpty"));
      return;
    }
    if (!(await flushSave())) return;
    const sourceItemId = selectedItemId;
    if (!sourceItemId || selectedItemIdRef.current !== sourceItemId) return;
    const sourceRevision = saveRevisionRef.current;

    setAiGenerating(true);
    setSaved(false);
    const sourceTitle = latestTitle.current;
    const sourceContent = latestContent.current;
    try {
      const generated = await generateAiSummary(sourceTitle, sourceContent);
      if (
        selectedItemIdRef.current !== sourceItemId
        || saveRevisionRef.current !== sourceRevision
        || latestTitle.current !== sourceTitle
        || latestContent.current !== sourceContent
      ) {
        useToastStore.getState().addToast("info", t("document:aiResultStale"));
        return;
      }
      latestSummary.current = generated;
      latestSummaryMode.current = "manual";
      setSummary(generated);
      setSummaryMode("manual");
      const savedResult = await triggerSave(sourceTitle, generated, sourceContent, "manual");
      if (!savedResult) return;
      useToastStore.getState().addToast("success", t("document:aiSummaryGenerated"));
    } catch (error) {
      console.error("AI summary generation failed:", error);
      if (
        selectedItemIdRef.current === sourceItemId
        && saveRevisionRef.current === sourceRevision
        && latestTitle.current === sourceTitle
        && latestContent.current === sourceContent
      ) {
        setSaved(true);
        useToastStore.getState().addToast("error", t("common:toast.aiSummaryFailed"));
      }
    } finally {
      setAiGenerating(false);
    }
  }

  function toggleAiTag(tag: string) {
    setSelectedAiTags((current) => current.includes(tag)
      ? current.filter((item) => item !== tag)
      : [...current, tag]);
  }

  async function handleGenerateAiTagSuggestions() {
    if (aiTagGenerating || !selectedItemId) return;
    if (!latestTitle.current.trim() && !latestContent.current.trim()) {
      useToastStore.getState().addToast("error", t("document:aiTagsEmpty"));
      return;
    }
    if (!(await flushSave())) return;
    const sourceItemId = selectedItemId;
    if (!sourceItemId || selectedItemIdRef.current !== sourceItemId) return;
    const sourceRevision = saveRevisionRef.current;

    setAiTagGenerating(true);
    const sourceTitle = latestTitle.current;
    const sourceContent = latestContent.current;
    try {
      const generated = await generateAiTagSuggestions(sourceTitle, sourceContent);
      if (
        selectedItemIdRef.current !== sourceItemId
        || saveRevisionRef.current !== sourceRevision
        || latestTitle.current !== sourceTitle
        || latestContent.current !== sourceContent
      ) {
        useToastStore.getState().addToast("info", t("document:aiResultStale"));
        return;
      }
      const existing = new Set(itemTags.map((tag) => tag.name.trim().toLowerCase()));
      const suggestions = generated
        .map((tag) => tag.trim().replace(/^#+/, "").trim())
        .filter((tag) => tag.length > 0 && !existing.has(tag.toLowerCase()))
        .filter((tag, index, all) => all.findIndex((item) => item.toLowerCase() === tag.toLowerCase()) === index)
        .slice(0, 8);
      setAiTagSuggestions(suggestions);
      setSelectedAiTags(suggestions);
      if (suggestions.length === 0) {
        useToastStore.getState().addToast("info", t("document:aiTagsNoSuggestions"));
        return;
      }
      setAiTagModalOpen(true);
    } catch (error) {
      console.error("AI tag suggestion failed:", error);
      if (
        selectedItemIdRef.current === sourceItemId
        && saveRevisionRef.current === sourceRevision
        && latestTitle.current === sourceTitle
        && latestContent.current === sourceContent
      ) useToastStore.getState().addToast("error", t("common:toast.aiTagsFailed"));
    } finally {
      setAiTagGenerating(false);
    }
  }

  async function handleApplyAiTags() {
    if (!selectedItemId || aiTagApplying || selectedAiTags.length === 0) return;
    setAiTagApplying(true);
    try {
      const seen = new Set<string>();
      const mergedTags = [...itemTags.map((tag) => tag.name), ...selectedAiTags]
        .map((tag) => tag.trim())
        .filter((tag) => {
          const key = tag.toLowerCase();
          if (!key || seen.has(key)) return false;
          seen.add(key);
          return true;
        });
      await setItemTags(selectedItemId, mergedTags);
      await fetchItemTags(selectedItemId);
      setAiTagModalOpen(false);
      useToastStore.getState().addToast("success", t("common:toast.aiTagsApplied"));
    } catch (error) {
      console.error("Applying AI tags failed:", error);
      useToastStore.getState().addToast("error", t("common:toast.aiTagsApplyFailed"));
    } finally {
      setAiTagApplying(false);
    }
  }

  async function handleTagChange(tagNames: string[]) {
    if (!selectedItemId) return;
    const seen = new Set<string>();
    const nextTags = tagNames
      .map((tag) => tag.trim())
      .filter((tag) => {
        const key = tag.toLowerCase();
        if (!key || seen.has(key)) return false;
        seen.add(key);
        return true;
      });
    await setItemTags(selectedItemId, nextTags);
    await fetchItemTags(selectedItemId);
  }

  async function handleBack() {
    if (!(await flushSave())) return;
    await onBackToPreview();
  }

  const handleDeleteAttachment = useCallback(async (attachment: AttachmentDto) => {
    // 先把编辑器中的未保存内容落盘，避免删除附件时覆盖掉用户刚刚的编辑。
    if (!(await flushSave())) return false;
    if (!(await deleteAttachment(attachment.id))) return false;

    const nextContent = removeAttachmentReferences(latestContent.current, attachment.id);
    if (nextContent !== latestContent.current) {
      latestContent.current = nextContent;
      setContent(nextContent);
      editorRef.current?.setValue(nextContent);
      await triggerSave(latestTitle.current, latestSummary.current, nextContent);
    }
    return true;
  }, [deleteAttachment, flushSave, triggerSave]);

  const handleInsertAttachment = useCallback((attachment: AttachmentDto) => {
    editorRef.current?.insertAttachment(attachment, isImageAttachment(attachment));
    setAttachmentModalOpen(false);
  }, []);

  const handleAddAttachment = useCallback((path: string) => {
    return selectedItemId ? addAttachment(selectedItemId, path) : Promise.resolve(null);
  }, [selectedItemId, addAttachment]);

  const handleAddAttachmentData = useCallback((filename: string, mimeType: string, data: string) => {
    return selectedItemId ? addAttachmentData(selectedItemId, filename, mimeType, data) : Promise.resolve(null);
  }, [selectedItemId, addAttachmentData]);

  const handleOpenAttachments = useCallback(() => {
    editorRef.current?.saveSelection();
    setAttachmentModalOpen(true);
  }, []);

  useEffect(() => {
    function handleAppCommand(event: Event) {
      const command = getAppCommandId(event);
      if (!command) return;

      if (command === "save-note") {
        void flushSave();
      } else if (command === "insert-image") {
        editorRef.current?.saveSelection();
        editorRef.current?.openImagePicker();
      } else if (command === "manage-attachments") {
        handleOpenAttachments();
      } else if (command === "restore-version") {
        setVersionPanelOpen(true);
      } else if (command === "copy-note") {
        const text = latestContent.current || latestSummary.current || latestTitle.current;
        if (!text) return;
        copyTextToSystemClipboard(text)
          .then(() => useToastStore.getState().addToast("success", t("common:toast.copySuccess")))
          .catch(() => useToastStore.getState().addToast("error", t("common:toast.copyFailed")));
      }
    }

    window.addEventListener(APP_COMMAND_EVENT, handleAppCommand);
    return () => window.removeEventListener(APP_COMMAND_EVENT, handleAppCommand);
  }, [flushSave, handleOpenAttachments, t]);

  async function handleToggleFavorite() {
    if (!selectedItemId) return;
    const next = !isFavorite;
    setIsFavorite(next);
    const echo = queueItemEcho(selectedItemId, { favorite: next });
    try {
      await updateItem(selectedItemId, { favorite: next });
    } catch (e) {
      removeItemEcho(echo);
      // 回滚乐观更新
      setIsFavorite(!next);
      console.error("Toggle favorite failed:", e);
      useToastStore.getState().addToast("error", t("common:toast.favoriteFailed"));
    }
  }

  async function handleSaveVersion() {
    if (!selectedItemId || !canSaveVersion) return;
    try {
      const version = await createVersion(
        selectedItemId,
        latestContent.current,
        t("document:manualSave"),
        formatNowAsName(),
      );
      setVersions((current) => [version as VersionDto, ...current].slice(0, 50));
      useToastStore.getState().addToast("success", t("common:toast.versionSaved"));
    } catch (e) {
      console.error("Create version failed:", e);
      useToastStore.getState().addToast("error", t("common:toast.versionSaveFailed"));
    }
  }

  async function handleUpdateVersionMeta(versionId: string, name: string, description: string) {
    try {
      const updated = await updateVersion(versionId, name, description);
      setVersions((current) => current.map((v) => (v.id === versionId ? (updated as VersionDto) : v)));
    } catch (e) {
      console.error("Update version meta failed:", e);
      useToastStore.getState().addToast("error", t("common:toast.versionMetaFailed"));
    }
  }

  async function handleRestore(version: VersionDto) {
    const itemId = selectedItemId;
    if (!itemId || !(await flushSave()) || selectedItemIdRef.current !== itemId) return;
    const restoreRevision = saveRevisionRef.current;
    setSaved(false);

    try {
      const updatedItem = await restoreVersion(version.id) as ItemDto;
      const restoredSummary = updatedItem.summary || "";
      const restoredSummaryMode = updatedItem.summary_mode === "manual" ? "manual" : "auto";
      if (useItemStore.getState().selectedItem?.id === itemId) {
        queueItemEcho(itemId, {
          title: updatedItem.title,
          summary: restoredSummary,
          content: updatedItem.content,
          summary_mode: restoredSummaryMode,
        });
      }
      useItemStore.setState((state) => ({
        items: state.items.map((item) => item.id === itemId ? updatedItem : item),
        selectedItem: state.selectedItem?.id === itemId ? updatedItem : state.selectedItem,
      }));

      if (selectedItemIdRef.current === itemId && saveRevisionRef.current !== restoreRevision) {
        const savedLatestEdits = await triggerSave(
          latestTitle.current,
          latestSummary.current,
          latestContent.current,
          latestSummaryMode.current,
        );
        if (savedLatestEdits) {
          useToastStore.getState().addToast("info", t("document:restoreVersionStale"));
        }
      } else if (selectedItemIdRef.current === itemId) {
        setContent(updatedItem.content);
        setTitle(updatedItem.title);
        setSummary(restoredSummary);
        setSummaryMode(restoredSummaryMode);
        latestTitle.current = updatedItem.title;
        latestSummary.current = restoredSummary;
        latestSummaryMode.current = restoredSummaryMode;
        latestContent.current = updatedItem.content;
        setSaved(true);
        editorRef.current?.setValue(updatedItem.content);
      }

      if (selectedItemIdRef.current === itemId) {
        setVersionsLoaded(false);
        try {
          const refreshedVersions = await getVersions(itemId);
          if (selectedItemIdRef.current === itemId) setVersions(refreshedVersions as VersionDto[]);
        } catch (refreshError) {
          console.error("Refresh versions after restore failed:", refreshError);
        } finally {
          if (selectedItemIdRef.current === itemId) setVersionsLoaded(true);
        }
      }

      if (selectedItemIdRef.current === itemId && saveRevisionRef.current !== restoreRevision) return;
      useToastStore.getState().addToast("success", t("common:toast.versionRestored"));
    } catch (e) {
      console.error("Restore version failed:", e);
      if (selectedItemIdRef.current === itemId) {
        setSaved(false);
        useToastStore.getState().addToast("error", t("common:toast.versionRestoreFailed"));
      }
    }
  }

  async function handleDeleteVersion(versionId: string) {
    try {
      await deleteVersion(versionId);
      setVersions((current) => current.filter((v) => v.id !== versionId));
      useToastStore.getState().addToast("success", t("common:toast.versionDeleted"));
    } catch (e) {
      console.error("Delete version failed:", e);
      useToastStore.getState().addToast("error", t("common:toast.versionDeleteFailed"));
    }
  }

  const charCount = useMemo(() => deferredContent.replace(/\s/g, "").length, [deferredContent]);
  const latestVersionContent = versions[0]?.content;
  const canSaveVersion = versionsLoaded
    && (latestVersionContent === undefined
      || normalizeForVersionCompare(content) !== normalizeForVersionCompare(latestVersionContent));

  return (
    <div
      className={`flex h-full min-h-0 flex-col ${showDocumentOutline ? "lg:pr-[var(--dock-reserved)]" : ""}`}
      style={showDocumentOutline ? ({ "--dock-reserved": `${getDockReservedWidth(dockPanelWidth)}px` } as React.CSSProperties) : undefined}
    >
      {/* 应用级右侧 dock：面板 + 贴右缘图标列（AI 问答为独立入口） */}
      <EditorDock
        variant="page"
        panels={{
          properties: <NotePropertiesPanel properties={properties} onChange={handlePropertiesChange} />,
          tags: (
            <TagsSection
              tags={itemTags}
              aiGenerating={aiTagGenerating}
              canGenerate={Boolean(title.trim() || content.trim())}
              onGenerate={() => { void handleGenerateAiTagSuggestions(); }}
              onManageTags={() => setTagPickerOpen(true)}
              onRemoveTag={(name) => { void handleTagChange(itemTags.filter((tag) => tag.name !== name).map((tag) => tag.name)); }}
            />
          ),
          summary: (
            <SummarySection
              summary={summary}
              onSummaryChange={handleSummaryChange}
              summaryMode={summaryMode}
              onSummaryModeChange={handleSummaryModeChange}
              aiGenerating={aiGenerating}
              canGenerate={Boolean(title.trim() || content.trim())}
              onRegenerate={() => { void handleRegenerateSummary(); }}
              onGenerateAi={() => { void handleGenerateAiSummary(); }}
            />
          ),
          outline: (
            <DocumentOutline
              headings={outline}
              visible
              onToggle={() => updateSetting("showDocumentOutline", false)}
              activeIndex={activeHeadingIndex}
              onSelect={(index) => {
                setActiveHeadingIndex(index);
                editorRef.current?.scrollToHeading(index);
              }}
              showToggle={false}
              className="min-h-0 flex-1"
            />
          ),
          chat: (
            <Suspense fallback={(
              <div className="grid h-full place-items-center text-xs text-[var(--muted)]" role="status" data-testid="doc-ai-chat-loading">
                {t("common:buttons.loading")}
              </div>
            )}>
              <AiChatPanel
                itemId={selectedItemId ?? ""}
                title={title}
                content={content}
              />
            </Suspense>
          ),
        }}
      />
    <div ref={editorWidth.ref} style={editorWidth.style} className="mx-auto flex h-full min-h-0 w-full max-w-4xl flex-col bg-[var(--app-bg)] p-2 sm:p-4" data-testid="document-editor-content">
      {/* Top toolbar: preview + title + actions */}
      <div className="mb-2 flex shrink-0 items-center gap-2 sm:mb-3" data-testid="document-editor-toolbar">
        <button
          className="inline-flex h-9 items-center gap-2 rounded-full px-3 text-sm text-[var(--text)] hover:bg-[var(--hover)]"
          type="button"
          data-testid="doc-back-btn"
          onClick={() => { void handleBack(); }}
        >
          <ArrowLeft className="h-4 w-4" />
          {t("document:back")}
        </button>
        <input
          className="app-editor-title min-w-0 flex-1 bg-transparent text-[var(--text)] outline-none placeholder:text-[var(--muted)]"
          type="text"
          data-testid="doc-title-input"
          value={title}
          onChange={(e) => handleTitleChange(e.currentTarget.value)}
          placeholder={t("document:titlePlaceholder")}
        />
        <div className="flex shrink-0 items-center gap-1" data-testid="document-editor-actions">
          <ContentWidthControl compact testId="document-editor-content-width-control" />
          <DocumentOutlineToggle
            visible={showDocumentOutline}
            onToggle={() => updateSetting("showDocumentOutline", !showDocumentOutline)}
            ariaLabel={t(showDocumentOutline ? "document:sidebar.hide" : "document:sidebar.show")}
          />
          <button
            className="relative grid h-9 w-9 place-items-center rounded-full bg-transparent text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"
            type="button"
            data-testid="doc-attachments-btn"
            aria-label={t("document:attachments")}
            title={t("document:attachments")}
            onPointerDown={handleOpenAttachments}
            onClick={handleOpenAttachments}
          >
            <Paperclip className="h-4 w-4" />
            {attachments.length > 0 && <span className="absolute -right-0.5 -top-0.5 min-w-4 rounded-full bg-[var(--accent)] px-1 text-[9px] leading-4 text-white">{attachments.length}</span>}
          </button>
          <ExportMenu
            itemId={selectedItemId ?? ""}
            title={title}
            content={content}
            attachments={attachments}
            disabled={!selectedItemId}
          />
          <button
            className={`grid h-9 w-9 place-items-center rounded-full ${isFavorite ? "bg-[var(--accent-soft)] text-[var(--accent)]" : "bg-transparent text-[var(--muted)] hover:bg-[var(--hover)] hover:text-[var(--text)]"}`}
            type="button"
            data-testid="doc-favorite-btn"
            role="switch"
            aria-checked={isFavorite}
            aria-label={isFavorite ? t("document:unfavorite") : t("document:favorite")}
            onClick={handleToggleFavorite}
          >
            <Star className="h-4 w-4" fill={isFavorite ? "currentColor" : "none"} />
          </button>
        </div>
      </div>

      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto lg:h-full lg:flex-row lg:overflow-hidden" data-testid="document-editor-main">
        {/* Editor */}
        <article className="flex min-h-[24rem] min-w-0 flex-col px-4 pb-4 pt-3 sm:px-5 sm:pb-5 sm:pt-4 lg:h-full lg:min-h-0 lg:flex-1" data-testid="document-editor-article">
          <div ref={editorViewportRef} className="h-full min-h-0 flex-1 overflow-hidden">
            <Suspense fallback={<div className="flex h-full items-center justify-center text-[var(--muted)]"><Loader2 className="mr-2 h-4 w-4" />{t("document:loadingEditor")}</div>}>
              <VditorEditor
                ref={editorRef}
                initialValue={content}
                onChange={handleContentChange}
                theme={resolveTheme(theme)}
                lang={getVditorLang()}
                attachments={attachments}
                onAddAttachment={handleAddAttachment}
                onAddAttachmentData={handleAddAttachmentData}
                onOpenAttachments={handleOpenAttachments}
              />
            </Suspense>
          </div>
        </article>
      </div>

      {/* Bottom status bar */}
      <div className="mt-2 flex shrink-0 flex-wrap items-center justify-between gap-2 px-1 text-xs text-[var(--muted)] safe-area-inset-bottom" data-testid="document-editor-status">
        <div className="flex items-center gap-3">
          <span data-testid="doc-save-status">{saved ? t("document:saved") : t("document:saving")}</span>
          <span>{t("document:charCount", { count: charCount })}</span>
        </div>
        <div className="flex items-center gap-3">
          <button
            className={`inline-flex items-center gap-1 rounded-full px-2 py-1 ${
              canSaveVersion
                ? "hover:bg-[var(--hover)] hover:text-[var(--text)]"
                : "cursor-not-allowed opacity-45"
            }`}
            type="button"
            data-testid="doc-save-version-btn"
            onClick={handleSaveVersion}
            disabled={!canSaveVersion}
            aria-disabled={!canSaveVersion}
            title={canSaveVersion ? t("document:saveVersionTooltip") : t("document:saveVersionDisabled")}
          >
            <Save className="h-3.5 w-3.5" />
            {t("document:saveVersion")}
          </button>
          <button
            className="inline-flex items-center gap-1 rounded-full px-2 py-1 hover:bg-[var(--hover)] hover:text-[var(--text)]"
            type="button"
            data-testid="doc-version-toggle"
            onClick={() => setVersionPanelOpen(true)}
            title={t("document:versionTooltip")}
          >
            <Clock className="h-3.5 w-3.5" />
            {t("document:version", { count: versions.length })}
          </button>
        </div>
      </div>

      {/* Version panel */}
      <VersionPanel
        open={versionPanelOpen}
        versions={versions}
        onClose={() => setVersionPanelOpen(false)}
        onRestore={handleRestore}
        onUpdateMeta={handleUpdateVersionMeta}
        onDelete={handleDeleteVersion}
        theme={resolveTheme(theme)}
      />
      <AttachmentManagerModal
        open={attachmentModalOpen}
        onClose={() => setAttachmentModalOpen(false)}
        itemId={selectedItemId ?? ""}
        onInsertAttachment={handleInsertAttachment}
        onDeleteAttachment={handleDeleteAttachment}
      />
      <AiTagSuggestionsModal
        open={aiTagModalOpen}
        suggestions={aiTagSuggestions}
        selectedTags={selectedAiTags}
        applying={aiTagApplying}
        onClose={() => setAiTagModalOpen(false)}
        onToggle={toggleAiTag}
        onApply={() => { void handleApplyAiTags(); }}
      />
      <TagPickerModal
        open={tagPickerOpen}
        onClose={() => setTagPickerOpen(false)}
        selectedTags={itemTags.map((tag) => tag.name)}
        onChange={(tags) => { void handleTagChange(tags); }}
        onOpenManager={() => {
          setTagPickerOpen(false);
          setTagManagerOpen(true);
        }}
      />
      <TagManagerModal
        open={tagManagerOpen}
        onClose={() => {
          setTagManagerOpen(false);
          if (selectedItemId) fetchItemTags(selectedItemId).catch(() => {});
        }}
      />
    </div>
    </div>
  );
}
