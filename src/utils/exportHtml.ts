import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
// eslint-disable-next-line import/no-webpack-loader-syntax
import katexCssRaw from "katex/dist/katex.min.css?raw";
import rehypeKatex from "rehype-katex";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import remarkBreaks from "remark-breaks";
import remarkDefinitionList, { defListHastHandlers } from "remark-definition-list";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import css from "highlight.js/lib/languages/css";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import type { Components } from "react-markdown";
import { stripFrontmatter } from "./frontmatter";
import {
  getAttachmentAssetUrl,
  getAttachmentIdFromSource,
  getAttachmentImageOptions,
  type MarkdownAttachment,
} from "./markdownAttachments";

hljs.registerLanguage("bash", bash);
hljs.registerLanguage("css", css);
hljs.registerLanguage("javascript", javascript);
hljs.registerLanguage("json", json);
hljs.registerLanguage("markdown", markdown);
hljs.registerLanguage("python", python);
hljs.registerLanguage("rust", rust);
hljs.registerLanguage("sql", sql);
hljs.registerLanguage("typescript", typescript);
hljs.registerLanguage("xml", xml);

const sanitizeSchema = {
  ...defaultSchema,
  protocols: {
    ...defaultSchema.protocols,
    src: [...(defaultSchema.protocols?.src ?? []), "data", "attachment"],
  },
};

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

function highlightToHtml(code: string, language?: string): string {
  try {
    if (language && hljs.getLanguage(language)) {
      return hljs.highlight(code, { language, ignoreIllegals: true }).value;
    }
    return hljs.highlightAuto(code).value;
  } catch {
    return escapeHtml(code);
  }
}

async function attachmentToDataUrl(attachment: MarkdownAttachment): Promise<string | null> {
  try {
    const url = getAttachmentAssetUrl(attachment);
    if (!url.startsWith("http") && !url.startsWith("asset") && !url.startsWith("blob")) {
      // 非浏览器开发环境（无 Tauri runtime）时 convertFileSrc 原样返回路径
      if (!url.startsWith("http://localhost") && !url.includes("asset.localhost") && !url.includes("://")) {
        return null;
      }
    }
    const response = await fetch(url);
    if (!response.ok) return null;
    const blob = await response.blob();
    const dataUrl = await new Promise<string | null>((resolve) => {
      const reader = new FileReader();
      reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : null);
      reader.onerror = () => resolve(null);
      reader.readAsDataURL(blob);
    });
    return dataUrl;
  } catch {
    return null;
  }
}

/** 收集正文中全部附件引用的 data URL（用于单文件 HTML 自包含）。 */
export async function collectAttachmentDataUrls(
  content: string,
  attachments: readonly MarkdownAttachment[],
): Promise<Map<string, string>> {
  const map = new Map<string, string>();
  for (const attachment of attachments) {
    map.set(attachment.id, "");
  }
  const referenced = content.match(/attachment:\/\/[^\s)\]]+/gi) ?? [];
  for (const reference of referenced) {
    const id = getAttachmentIdFromSource(reference);
    const attachment = id ? attachments.find((candidate) => candidate.id === id) : undefined;
    if (!attachment || map.get(attachment.id)) continue;
    const dataUrl = await attachmentToDataUrl(attachment);
    if (dataUrl) map.set(attachment.id, dataUrl);
  }
  return map;
}

export interface BuildNoteHtmlOptions {
  title: string;
  content: string;
  attachments: readonly MarkdownAttachment[];
  lang: "zh_CN" | "en_US";
}

const EXPORT_CSS = `
:root { color-scheme: light; }
* { box-sizing: border-box; }
body {
  margin: 0; padding: 48px 24px 64px;
  background: #ffffff; color: #171717;
  font-family: "Noto Sans SC", -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
  font-size: 16px; line-height: 1.75;
}
.qn-export { max-width: 760px; margin: 0 auto; }
.qn-export-header { border-bottom: 1px solid rgba(23, 23, 23, 0.09); padding-bottom: 20px; margin-bottom: 28px; }
.qn-export-title { font-size: 28px; font-weight: 700; line-height: 1.35; margin: 0 0 8px; word-break: break-word; }
.qn-export-date { font-size: 13px; color: #6b7280; }
.qn-export-footer { margin-top: 48px; padding-top: 16px; border-top: 1px solid rgba(23, 23, 23, 0.09); font-size: 12px; color: #a3a3a3; text-align: center; }
h1, h2, h3, h4, h5, h6 { font-weight: 600; line-height: 1.35; margin: 1.6em 0 0.6em; word-break: break-word; }
h1 { font-size: 24px; } h2 { font-size: 21px; } h3 { font-size: 18px; } h4 { font-size: 16px; }
p { margin: 0.6em 0; }
a { color: #2383e2; text-decoration: none; }
a:hover { text-decoration: underline; }
ul, ol { padding-left: 1.6em; margin: 0.5em 0; }
li { margin: 0.25em 0; }
blockquote {
  margin: 0.8em 0; padding: 2px 0 2px 14px;
  border-left: 3px solid rgba(55, 53, 47, 0.4); color: rgba(55, 53, 47, 0.75);
}
code { font-family: "JetBrains Mono", Consolas, monospace; font-size: 0.88em; }
:not(pre) > code {
  background: rgba(135, 131, 120, 0.15); color: #eb5757;
  border-radius: 4px; padding: 2px 5px;
}
pre {
  background: #f7f6f3; border: 1px solid rgba(55, 53, 47, 0.06);
  border-radius: 8px; padding: 14px 16px; overflow-x: auto; line-height: 1.6;
}
pre code { color: rgb(55, 53, 47); background: transparent; padding: 0; font-size: 14px; }
table { border-collapse: collapse; margin: 1em 0; width: 100%; font-size: 14.5px; }
th, td { border: 1px solid rgba(55, 53, 47, 0.16); padding: 7px 12px; text-align: left; }
th { font-weight: 600; background: rgba(55, 53, 47, 0.04); }
img { max-width: 100%; height: auto; }
.qn-image-frame { display: block; text-align: center; margin: 1em auto; }
.qn-image-caption { display: block; font-size: 13px; color: rgba(55, 53, 47, 0.45); margin-top: 6px; }
hr { border: none; border-top: 1px solid rgba(55, 53, 47, 0.12); margin: 1.8em 0; }
mark { background: rgba(255, 212, 0, 0.4); }
.katex-display { overflow-x: auto; overflow-y: hidden; padding: 4px 0; }
`;

/** 生成自包含单文件 HTML（图片转 data URL；katex/highlight 样式走 CDN，离线时优雅降级）。 */
export async function buildNoteHtmlDocument(options: BuildNoteHtmlOptions): Promise<string> {
  const { title, content, attachments, lang } = options;
  const body = stripFrontmatter(content);
  const dataUrls = await collectAttachmentDataUrls(body, attachments);

  const components: Components = {
    img: ({ src, alt }) => {
      if (!src || typeof src !== "string") return createElement("img", { alt: alt ?? "" });
      const id = getAttachmentIdFromSource(src);
      const dataUrl = id ? dataUrls.get(id) : undefined;
      const imageOptions = getAttachmentImageOptions(src);
      const style: Record<string, string> = {};
      if (imageOptions.width) {
        style.width = `${imageOptions.width}px`;
        style.maxWidth = "100%";
      }
      const frameProps: Record<string, unknown> = { className: "qn-image-frame" };
      if (imageOptions.align) {
        frameProps.style = { textAlign: imageOptions.align };
      }
      return createElement(
        "span",
        frameProps,
        createElement("img", {
          src: dataUrl || src,
          "data-attachment": id ?? undefined,
          alt: alt ?? "",
          style,
        }),
        alt ? createElement("span", { className: "qn-image-caption" }, alt) : null,
      );
    },
    code: ({ className, children }) => {
      const language = /language-([\w-]+)/.exec(className || "")?.[1];
      const raw = String(children ?? "").replace(/\n$/, "");
      if (!language && !raw.includes("\n")) {
        return createElement("code", { className }, children);
      }
      // 图表（mermaid/flowchart）依赖 JS 渲染，静态 HTML 无法执行：输出提示 + 原文
      if (language === "mermaid" || language === "flowchart") {
        return createElement(
          "div",
          { className: "qn-diagram-note" },
          createElement(
            "p",
            { style: { color: "#6b7280", fontStyle: "italic", margin: "0 0 6px" } },
            "📌 图表（" + language + "）在导出的 HTML 中不渲染，源码保留如下",
          ),
          createElement(
            "pre",
            null,
            createElement("code", { className: `language-${language}` }, raw),
          ),
        );
      }
      const html = highlightToHtml(raw, language);
      return createElement(
        "pre",
        null,
        createElement("code", {
          className: `hljs${language ? ` language-${language}` : ""}`,
          dangerouslySetInnerHTML: { __html: html },
        }),
      );
    },
  };

  const bodyHtml = renderToStaticMarkup(
    createElement(
      ReactMarkdown,
      {
        remarkPlugins: [remarkGfm, remarkBreaks, remarkMath, remarkDefinitionList],
        remarkRehypeOptions: { handlers: defListHastHandlers },
        rehypePlugins: [rehypeRaw, [rehypeSanitize, sanitizeSchema], rehypeKatex],
        urlTransform: (url: string) => {
          const normalized = url.toLowerCase();
          return normalized.startsWith("attachment://") || normalized.startsWith("note://")
            ? url
            : defaultUrlTransform(url);
        },
        components,
      },
      body,
    ),
  );

  const date = new Date().toLocaleDateString(lang === "en_US" ? "en-US" : "zh-CN", {
    year: "numeric",
    month: "long",
    day: "numeric",
  });
  const footer = lang === "en_US" ? "Exported from QuantaNote" : "由 QuantaNote 导出";

  // KaTeX 样式内嵌（离线可打开）；CSS 内的相对字体路径改为 CDN 绝对路径：
  // 在线时字体正常加载，离线时公式结构与排版仍完整（仅个别大符号字体缺失）
  const katexCss = katexCssRaw.replace(/url\((['"]?)fonts\//g, "url($1https://cdn.jsdelivr.net/npm/katex@0.18.4/dist/fonts/");

  return `<!DOCTYPE html>
<html lang="${lang === "en_US" ? "en" : "zh-CN"}">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escapeHtml(title)}</title>
<style>${katexCss}</style>
<style>${EXPORT_CSS}</style>
</head>
<body>
<div class="qn-export">
  <header class="qn-export-header">
    <h1 class="qn-export-title">${escapeHtml(title)}</h1>
    <div class="qn-export-date">${date}</div>
  </header>
  <main>${bodyHtml}</main>
  <footer class="qn-export-footer">${footer}</footer>
</div>
</body>
</html>`;
}
