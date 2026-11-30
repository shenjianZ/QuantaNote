//! 笔记 PDF 导出：Markdown → typst 源码 → typst 编译 → PDF。
//!
//! typst 以库形式嵌入（纯 Rust 链路），中文字体走系统字体扫描
//! （Windows 微软雅黑 / macOS 苹方 / Linux 与 Android Noto Sans CJK）。
//! 性能关键点：**TypstEngine 全局缓存**（字体扫描数秒，只做一次），
//! 标题/日期/正文经 sys.inputs 传入，附件图片由文件系统 resolver 相对数据目录原位解析。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::db::DbState;
use crate::error::AppError;
use crate::services::markdown_io_service::strip_markdown_frontmatter;
use crate::services::storage_service;
use crate::utils::paths;

// ---------- markdown → typst 转换 ----------

#[cfg(test)]
fn escape_typst_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '#'
                | '$'
                | '*'
                | '_'
                | '`'
                | '['
                | ']'
                | '@'
                | '\''
                | '"'
                | '<'
                | '>'
                | '~'
                | '/'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn escape_typst_raw(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 行内元素转换：`code`、**粗体**、~~删除线~~、![图片](attachment://)、[链接](url)、$公式$ 原文保留。
///
/// 以"剩余字符串"滑动游标实现（避免字节/字符索引混用导致中文多字节错位）。
/// 行内附件图片命中 `attachment_paths` 时输出数据目录相对路径的 #box[image]，否则退化占位说明。
fn inline_to_typst(text: &str, attachment_paths: &HashMap<String, String>) -> String {
    let mut rest = text;
    let mut out = String::with_capacity(text.len());

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                out.push_str(&format!("#raw(\"{}\")", escape_typst_raw(&after[..end])));
                rest = &after[end + 1..];
                continue;
            }
        }
        // 删除线 ~~text~~ → #strike[text]（~ 在 typst 中是转义字符，需先拦截）
        if let Some(after) = rest.strip_prefix("~~") {
            if let Some(end) = after.find("~~") {
                out.push_str("#strike[");
                out.push_str(&inline_to_typst(&after[..end], attachment_paths));
                out.push(']');
                rest = &after[end + 2..];
                continue;
            }
        }
        // 行内附件图片：与链接语法同形，需在 [ 链接分支之前拦截
        if let Some(after_bang) = rest.strip_prefix("![") {
            if let Some(label_end) = after_bang.find("](") {
                let alt = &after_bang[..label_end];
                let after_label = &after_bang[label_end + 2..];
                if let Some(url_end) = after_label.find(')') {
                    let source = &after_label[..url_end];
                    match attachment_id_from_source(source)
                        .and_then(|id| attachment_paths.get(&id).map(|p| (id, p.clone())))
                    {
                        Some((_, relative)) => {
                            out.push_str(&format!(
                                "#box[image(\"{}\", width: 38%)]",
                                escape_typst_raw(&relative)
                            ));
                        }
                        None => {
                            // 附件缺失或外链图片，保留说明文字
                            out.push_str(&format!(
                                "#emph[图: {}]",
                                inline_to_typst(alt, attachment_paths)
                            ));
                        }
                    }
                    rest = &after_label[url_end + 1..];
                    continue;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**") {
                out.push('*');
                out.push_str(&inline_to_typst(&after[..end], attachment_paths));
                out.push('*');
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('$') {
            if let Some(end) = after.find('$') {
                let formula = &after[..end];
                // KaTeX 与 typst math 语法不完全兼容，原文保留为等宽展示
                out.push_str(&format!(
                    "#raw(\"{}\", block: true)",
                    escape_typst_raw(formula)
                ));
                rest = &after[end + 1..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(label_end) = after.find(']') {
                if let Some(after_label) = after[label_end..].strip_prefix("](") {
                    if let Some(url_end) = after_label.find(')') {
                        let label = &after[..label_end];
                        let url = &after_label[..url_end];
                        out.push_str(&format!(
                            "#link(\"{}\")[{}]",
                            escape_typst_raw(url),
                            inline_to_typst(label, attachment_paths)
                        ));
                        rest = &after_label[url_end + 1..];
                        continue;
                    }
                }
            }
        }
        // 单字符普通文本
        let ch = rest.chars().next().expect("non-empty rest");
        if matches!(
            ch,
            '\\' | '#'
                | '$'
                | '*'
                | '_'
                | '`'
                | '['
                | ']'
                | '@'
                | '\''
                | '"'
                | '<'
                | '>'
                | '~'
                | '/'
        ) {
            out.push('\\');
        }
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn parse_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed
        .strip_prefix('|')
        .and_then(|v| v.strip_suffix('|'))
        .unwrap_or(trimmed);
    inner
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let t = cell.replace(' ', "");
            !t.is_empty() && t.chars().all(|c| c == '-' || c == ':')
        })
}

fn flush_table(
    out: &mut String,
    rows: &mut Vec<Vec<String>>,
    attachment_paths: &HashMap<String, String>,
) {
    if rows.is_empty() {
        return;
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let mut cells = String::new();
    for row in rows.iter() {
        for column in 0..columns {
            let cell = row.get(column).cloned().unwrap_or_default();
            cells.push_str(&format!("[{}], ", inline_to_typst(&cell, attachment_paths)));
        }
    }
    let cells = cells.trim_end_matches(", ");
    out.push_str(&format!(
        "#table(columns: {}, inset: 6pt, stroke: 0.5pt + luma(200), {})\n#v(0.6em)\n",
        columns, cells
    ));
    rows.clear();
}

fn attachment_id_from_source(source: &str) -> Option<String> {
    let rest = source.strip_prefix("attachment://")?;
    let id = rest.split(['#', '?', ')', ' ']).next()?;
    if id.is_empty() {
        None
    } else {
        Some(storage_service::decode_percent_component(id))
    }
}

/// Markdown → typst 源码正文（标题/列表/引用/代码块/表格/图片/行内元素）。
///
/// `attachment_paths`：attachment_id → 相对数据目录的文件路径（如 `attachments/<item>/<file>`）。
/// 命中的图片生成 `#image("<相对路径>")`（由引擎的文件系统 resolver 相对数据目录解析）；
/// 缺失/外链图片输出斜体占位说明。
pub fn markdown_to_typst(content: &str, attachment_paths: &HashMap<String, String>) -> String {
    let body = strip_markdown_frontmatter(content);
    let mut out = String::new();
    let mut in_fence = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();

    for line in body.lines() {
        let trimmed = line.trim_start();

        if trimmed.starts_with("```") {
            flush_table(&mut out, &mut table_rows, attachment_paths);
            if in_fence {
                out.push_str("```\n");
            } else {
                let language = trimmed[3..].trim();
                // mermaid/flowchart 图表在 typst 中无法渲染：先给提示行再保留源码
                if language == "mermaid" || language == "flowchart" {
                    out.push_str("#text(size: 9pt, fill: luma(130))[📌 图表（mermaid）在 PDF 导出中未渲染，源码保留如下]\n");
                }
                out.push_str(&format!("```{}\n", language));
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push_str(line);
            out.push('\n');
            continue;
        }

        // 表格行（连续收集）
        if trimmed.starts_with('|') {
            let cells = parse_table_row(trimmed);
            if is_separator_row(&cells) {
                continue;
            }
            table_rows.push(cells);
            continue;
        }
        flush_table(&mut out, &mut table_rows, attachment_paths);

        // 标题（# 到 ######）
        if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) {
                let rest = trimmed[level..].trim_start();
                out.push_str(&"=".repeat(level));
                out.push(' ');
                out.push_str(&inline_to_typst(rest, attachment_paths));
                out.push('\n');
                continue;
            }
        }

        // 引用
        if let Some(rest) = trimmed.strip_prefix('>') {
            out.push_str(&format!(
                "#quote[{}]\n",
                inline_to_typst(rest.trim(), attachment_paths)
            ));
            continue;
        }

        // 整行图片（附件引用 → 数据目录内相对路径）
        if trimmed.starts_with("![") && trimmed.ends_with(')') && trimmed.contains("](") {
            let rest = &trimmed[2..];
            if let Some(label_end) = rest.find("](") {
                let alt = &rest[..label_end];
                let source = rest[label_end + 2..].trim_end_matches(')');
                let id = source
                    .to_ascii_lowercase()
                    .strip_prefix("attachment://")
                    .map(|_| attachment_id_from_source(source))
                    .flatten();
                if let Some(relative) = id.as_deref().and_then(|id| attachment_paths.get(id)) {
                    out.push_str(&format!(
                        "#align(center)[#image(\"{}\", width: 82%)]\n",
                        escape_typst_raw(relative)
                    ));
                    if !alt.is_empty() {
                        out.push_str(&format!(
                            "#align(center)[#text(size: 9pt, fill: luma(130))[{}]]\n",
                            inline_to_typst(alt, attachment_paths)
                        ));
                    }
                    continue;
                }
                // 附件缺失或外链图片，保留说明文字
                out.push_str(&format!(
                    "#emph[图: {}]\n",
                    inline_to_typst(alt, attachment_paths)
                ));
                continue;
            }
        }

        // 无序 / 有序列表：按原始行缩进输出嵌套层级（typst 以 2 空格缩进表示嵌套，每 2 空格一级）
        let indent = line.len() - line.trim_start().len();
        let level = (indent / 2).min(4);
        let nest_indent = if level == 0 {
            String::new()
        } else {
            " ".repeat(level * 2)
        };
        if let Some(rest) = trimmed.strip_prefix("- ").or(trimmed.strip_prefix("* ")) {
            // 任务列表：- [ ] 未完成 / - [x] 已完成
            let (checkbox, rest) = if let Some(after) = rest.strip_prefix("[ ] ") {
                ("☐ ", after)
            } else if rest.strip_prefix("[x] ").is_some() || rest.strip_prefix("[X] ").is_some() {
                let after = &rest[4..];
                ("☑ ", after)
            } else {
                ("", rest)
            };
            out.push_str(&nest_indent);
            out.push_str("- ");
            if !checkbox.is_empty() {
                out.push_str(checkbox);
            }
            out.push_str(&inline_to_typst(rest, attachment_paths));
            out.push('\n');
            continue;
        }
        let ordered: Vec<char> = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !ordered.is_empty() && trimmed[ordered.len()..].starts_with(". ") {
            let rest = &trimmed[ordered.len() + 2..];
            out.push_str(&nest_indent);
            out.push_str("+ ");
            out.push_str(&inline_to_typst(rest, attachment_paths));
            out.push('\n');
            continue;
        }

        if trimmed.is_empty() {
            out.push('\n');
        } else {
            out.push_str(&inline_to_typst(trimmed, attachment_paths));
            out.push('\n');
        }
    }
    flush_table(&mut out, &mut table_rows, attachment_paths);
    if in_fence {
        out.push_str("```\n");
    }
    out
}

/// 固定模板：标题/日期/正文经 sys.inputs 传入（正文为生成的 typst 源码字符串，eval 执行），
/// 引擎（含字体扫描结果）因此可以全局缓存复用。
const PDF_TEMPLATE: &str = r#"#let d = sys.inputs
#set page(paper: "a4", margin: (x: 2.2cm, y: 2.6cm), numbering: "1")
#set text(font: ("Noto Sans SC", "Source Han Sans SC", "Microsoft YaHei", "PingFang SC", "Noto Sans CJK SC", "Helvetica", "Arial"), size: 11pt, lang: "zh", region: "cn")
#set par(justify: true, leading: 0.75em)
#align(center, text(size: 19pt, weight: 700)[#d.title])
#align(center, text(size: 9pt, fill: luma(130))[#d.date])
#v(0.9em)
#line(length: 100%, stroke: 0.6pt + luma(210))
#v(0.4em)
#eval(d.body, mode: "markup")
"#;

/// 引擎缓存：字体扫描（数秒，Windows 上逐个解析系统字体）只在首次导出时执行一次。
static PDF_ENGINE: OnceLock<
    Mutex<Option<typst_as_lib::TypstEngine<typst_as_lib::TypstTemplateMainFile>>>,
> = OnceLock::new();

fn get_pdf_engine() -> Result<
    std::sync::MutexGuard<
        'static,
        Option<typst_as_lib::TypstEngine<typst_as_lib::TypstTemplateMainFile>>,
    >,
    AppError,
> {
    let cell = PDF_ENGINE.get_or_init(|| Mutex::new(None));
    cell.lock().map_err(|e| AppError::SyncError(e.to_string()))
}

fn init_pdf_engine() -> typst_as_lib::TypstEngine<typst_as_lib::TypstTemplateMainFile> {
    typst_as_lib::TypstEngine::builder()
        .main_file(PDF_TEMPLATE)
        .search_fonts_with(
            typst_as_lib::typst_kit_options::TypstKitFontOptions::default()
                .include_system_fonts(true),
        )
        // 附件图片相对数据目录解析：正文生成的 image 路径即 attachments/<item>/<file>
        // 不缓存文件字节，避免同一路径的附件更新后仍导出旧图片。
        .add_file_resolver(typst_as_lib::file_resolver::FileSystemResolver::new(
            paths::quantanote_dir(),
        ))
        // 保留最近几次编译使用的排版缓存，避免每次导出都从头排版。
        .comemo_evict_max_age(Some(5))
        .build()
}

/// 单篇笔记导出 PDF。首跑含字体扫描（秒级），后续导出复用缓存的引擎，只做排版。
pub fn export_note_pdf_blocking(db: &DbState, item_id: &str, path: &str) -> Result<(), AppError> {
    let total_start = Instant::now();
    let mut stage = Instant::now();
    let item = crate::repositories::item_repository::get_item(db, item_id)?;
    let content = item.content.clone();
    let title = item.title.clone();

    // attachment_id → 相对数据目录路径（图片原位解析，不再整读字节注入）
    let mut attachment_paths: HashMap<String, String> = HashMap::new();
    let data_dir = paths::quantanote_dir();
    for reference in storage_service::collect_attachment_references(&content) {
        let file_path: Option<String> = {
            let conn = db
                .conn
                .lock()
                .map_err(|e| AppError::Database(e.to_string()))?;
            conn.query_row(
                "SELECT file_path FROM attachments WHERE id = ?1",
                rusqlite::params![reference],
                |row| row.get(0),
            )
            .ok()
        };
        if let Some(file_path) = file_path {
            if let Ok(full) = crate::services::data_io_service::resolve_safe_attachment_path(
                &data_dir, &file_path,
            ) {
                if full.is_file() {
                    attachment_paths.insert(reference, file_path.replace('\\', "/"));
                }
            }
        }
    }

    let read_elapsed = stage.elapsed();
    stage = Instant::now();
    let body = markdown_to_typst(&content, &attachment_paths);
    let date = chrono::Local::now().format("%Y年%m月%d日").to_string();
    let inputs = typst::foundations::dict! {
        "title" => title,
        "date" => date,
        "body" => body,
    };

    let convert_elapsed = stage.elapsed();
    stage = Instant::now();
    let mut guard = get_pdf_engine()?;
    let lock_elapsed = stage.elapsed();
    stage = Instant::now();
    if guard.is_none() {
        *guard = Some(init_pdf_engine());
    }
    let init_elapsed = stage.elapsed();
    let engine = guard.as_ref().expect("engine initialized");

    stage = Instant::now();
    let compile_result = engine.compile_with_input(inputs);
    let document: typst_layout::PagedDocument = compile_result
        .output
        .map_err(|error| AppError::Validation(format!("PDF 排版失败: {:?}", error)))?;
    let compile_elapsed = stage.elapsed();
    drop(guard);
    stage = Instant::now();
    let pdf = typst_pdf::pdf(&document, &Default::default())
        .map_err(|error| AppError::Validation(format!("PDF 生成失败: {:?}", error)))?;
    let pdf_elapsed = stage.elapsed();
    stage = Instant::now();
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Io(e.to_string()))?;
        }
    }
    std::fs::write(path, pdf).map_err(|e| AppError::Io(e.to_string()))?;
    #[cfg(test)]
    eprintln!("PDF timings: read={read_elapsed:?}, convert={convert_elapsed:?}, lock={lock_elapsed:?}, init={init_elapsed:?}, compile={compile_elapsed:?}, pdf={pdf_elapsed:?}, write={:?}, total={:?}", stage.elapsed(), total_start.elapsed());
    log::debug!("PDF export timings: read={read_elapsed:?}, convert={convert_elapsed:?}, lock={lock_elapsed:?}, init={init_elapsed:?}, compile={compile_elapsed:?}, pdf={pdf_elapsed:?}, write={:?}, total={:?}", stage.elapsed(), total_start.elapsed());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_typst_special_characters() {
        assert_eq!(escape_typst_text("a#b$c"), "a\\#b\\$c");
        assert_eq!(escape_typst_text("100%_done"), "100%\\_done");
    }

    #[test]
    fn inline_converts_code_bold_link_and_formula() {
        assert_eq!(
            inline_to_typst("`x = 1`", &HashMap::new()),
            "#raw(\"x = 1\")"
        );
        assert_eq!(inline_to_typst("**重要**", &HashMap::new()), "*重要*");
        assert_eq!(
            inline_to_typst("[官网](https://example.com)", &HashMap::new()),
            "#link(\"https://example.com\")[官网]"
        );
        assert_eq!(
            inline_to_typst("$x^2$", &HashMap::new()),
            "#raw(\"x^2\", block: true)"
        );
    }

    #[test]
    fn block_elements_convert_headings_lists_quotes_tables() {
        let markdown = "---\nstatus: done\n---\n# 标题\n\n- 甲项\n- 乙项\n\n1. 第一\n2. 第二\n\n> 引用内容\n\n| 列A | 列B |\n| --- | --- |\n| 1 | 2 |\n";
        let typst = markdown_to_typst(markdown, &HashMap::new());
        assert!(typst.contains("= 标题"));
        assert!(typst.contains("- 甲项"));
        assert!(typst.contains("+ 第一"));
        assert!(typst.contains("#quote[引用内容]"));
        assert!(typst.contains("#table(columns: 2"));
        assert!(typst.contains("[列A], [列B]"));
        assert!(!typst.contains("status"));
    }

    #[test]
    fn fenced_code_passes_through() {
        let markdown = "```rust\nfn main() {}\n```";
        let typst = markdown_to_typst(markdown, &HashMap::new());
        assert!(typst.contains("```rust\nfn main() {}\n```"));
    }

    #[test]
    fn attachment_image_uses_data_dir_relative_path() {
        let markdown = "![示意图](attachment://att-abc123)";
        let mut paths = HashMap::new();
        paths.insert(
            "att-abc123".to_string(),
            "attachments/item-1/att-abc12-图.png".to_string(),
        );
        let typst = markdown_to_typst(markdown, &paths);
        assert!(typst.contains("#image(\"attachments/item-1/att-abc12-图.png\", width: 82%)"));
        assert!(typst.contains("示意图"));
        // 缺失附件映射时输出占位说明
        let typst = markdown_to_typst(markdown, &HashMap::new());
        assert!(typst.contains("#emph[图: 示意图]"));
    }

    #[test]
    fn strikethrough_converts_to_strike() {
        assert_eq!(
            inline_to_typst("~~过期~~", &HashMap::new()),
            "#strike[过期]"
        );
        assert_eq!(
            inline_to_typst("前 ~~删 **粗** 除~~ 后", &HashMap::new()),
            "前 #strike[删 *粗* 除] 后"
        );
        // 未闭合的 ~~ 按普通文本转义，不误吞
        assert!(inline_to_typst("波浪~~线", &HashMap::new()).contains("波浪"));
    }

    #[test]
    fn inline_attachment_image_becomes_boxed_image() {
        let mut paths = HashMap::new();
        paths.insert(
            "att-inline9".to_string(),
            "attachments/item-9/att-inlin-小图.png".to_string(),
        );
        let typst = inline_to_typst("行内 ![小图](attachment://att-inline9) 继续文字", &paths);
        assert!(
            typst.contains("#box[image(\"attachments/item-9/att-inlin-小图.png\", width: 38%)]")
        );
        assert!(typst.contains("继续文字"));
        // 外链/缺失附件的行内图片退化为文字说明
        let external = inline_to_typst("看 ![照片](https://example.com/a.png) 这里", &paths);
        assert!(external.contains("#emph[图: 照片]"));
        assert!(!external.contains("#image"));
    }

    #[test]
    fn nested_and_task_lists_keep_indentation() {
        let markdown = "- 甲项\n  - 子项A\n  - 子项B\n- 乙项\n\n- [ ] 待办\n- [x] 已办\n";
        let typst = markdown_to_typst(markdown, &HashMap::new());
        assert!(typst.contains("- 甲项"));
        assert!(typst.contains("  - 子项A"));
        assert!(typst.contains("  - 子项B"));
        // 任务列表复选框
        assert!(typst.contains("- ☐ 待办"));
        assert!(typst.contains("- ☑ 已办"));
    }

    /// 真实 typst 编译冒烟测试：验证系统字体扫描与 PDF 输出链路。
    #[test]
    #[ignore = "依赖系统字体扫描，耗时较长，手动执行"]
    fn compiles_simple_document_to_pdf() {
        let db = crate::test_support::test_db();
        let item = crate::services::item_service::create_item(
            &db,
            "中文 PDF 测试".to_string(),
            "note".to_string(),
            Some("# 一级标题\n\n正文 **加粗** 与 `代码`。\n\n- 列表项\n".to_string()),
        )
        .expect("create item");
        let dir = crate::test_support::unique_temp_dir("pdf");
        let path = dir.join("out.pdf");

        // 首跑：含字体扫描（引擎构建），计时输出便于观察缓存效果
        let first = std::time::Instant::now();
        export_note_pdf_blocking(&db, &item.id, &path.to_string_lossy()).expect("export pdf");
        let first_elapsed = first.elapsed();

        // 二跑：复用缓存引擎，只做排版，应显著快于首跑
        let second = std::time::Instant::now();
        let path2 = dir.join("out2.pdf");
        export_note_pdf_blocking(&db, &item.id, &path2.to_string_lossy())
            .expect("export pdf again");
        let second_elapsed = second.elapsed();

        println!("first export (engine build + compile): {first_elapsed:?}");
        println!("second export (cached engine): {second_elapsed:?}");
        let bytes = std::fs::read(&path).expect("read pdf");
        assert!(bytes.len() > 1000);
        assert!(bytes.starts_with(b"%PDF"));

        let long_item = crate::services::item_service::create_item(
            &db,
            "另一篇长文".to_string(),
            "note".to_string(),
            Some(format!("# 长文\n\n{}\n\n| 甲 | 乙 |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn main() {{}}\n```", "中文长段落。".repeat(200))),
        ).expect("create long item");
        let long_path = dir.join("long.pdf");
        export_note_pdf_blocking(&db, &long_item.id, &long_path.to_string_lossy())
            .expect("export long note");
        export_note_pdf_blocking(&db, &long_item.id, &long_path.to_string_lossy())
            .expect("export long note again");
        assert_ne!(bytes, std::fs::read(long_path).expect("read long pdf"));

        let handles: Vec<_> = (0..2)
            .map(|index| {
                let db = db.clone();
                let id = item.id.clone();
                let path = dir.join(format!("concurrent-{index}.pdf"));
                std::thread::spawn(move || {
                    export_note_pdf_blocking(&db, &id, &path.to_string_lossy())
                })
            })
            .collect();
        for handle in handles {
            handle
                .join()
                .expect("export thread")
                .expect("concurrent export");
        }
        assert!(export_note_pdf_blocking(&db, &item.id, &dir.to_string_lossy()).is_err());
    }

    #[test]
    #[ignore = "需要字体扫描，手动验证真实排版"]
    fn eval_resolves_attachment_images() {
        let dir = crate::test_support::unique_temp_dir("pdf-image");
        std::fs::write(dir.join("test.svg"), b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='red'/></svg>").unwrap();
        let engine = typst_as_lib::TypstEngine::builder()
            .main_file(PDF_TEMPLATE)
            .search_fonts_with(
                typst_as_lib::typst_kit_options::TypstKitFontOptions::default()
                    .include_system_fonts(true),
            )
            .add_file_resolver(typst_as_lib::file_resolver::FileSystemResolver::new(
                dir.clone(),
            ))
            .comemo_evict_max_age(Some(5))
            .build();
        let inputs = typst::foundations::dict! {
            "title" => "图片测试",
            "date" => "2026",
            "body" => "#image(\"test.svg\")",
        };
        let first = engine
            .compile_with_input::<_, typst_layout::PagedDocument>(inputs.clone())
            .output
            .expect("image compilation");
        let first_pdf = typst_pdf::pdf(&first, &Default::default()).unwrap();
        std::fs::write(dir.join("test.svg"), b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='blue'/></svg>").unwrap();
        let second = engine
            .compile_with_input::<_, typst_layout::PagedDocument>(inputs)
            .output
            .expect("updated image compilation");
        let second_pdf = typst_pdf::pdf(&second, &Default::default()).unwrap();
        assert_ne!(first_pdf, second_pdf, "updated image must be read again");
    }
}
