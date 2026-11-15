//! 笔记 PDF 导出：Markdown → typst 源码 → typst 编译 → PDF。
//!
//! typst 以库形式嵌入（纯 Rust 链路），中文字体走系统字体扫描
//! （Windows 微软雅黑 / macOS 苹方 / Linux 与 Android Noto Sans CJK）。
//! 附件图片以字节注入 typst 文件系统（assets/<attachment_id>）。

use crate::db::DbState;
use crate::error::AppError;
use crate::services::data_io_service::resolve_safe_attachment_path;
use crate::services::markdown_io_service::strip_markdown_frontmatter;
use crate::services::storage_service;
use crate::utils::paths;

// ---------- markdown → typst 转换 ----------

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
fn inline_to_typst(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;

    while index < chars.len() {
        let rest: String = chars[index..].iter().collect();
        if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                let code: String = rest[1..1 + end].to_string();
                out.push_str(&format!("#raw(\"{}\")", escape_typst_raw(&code)));
                index += end + 2;
                continue;
            }
        }
        // 删除线 ~~text~~ → #strike[text]（~ 在 typst 中是转义字符，需先拦截）
        if rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~") {
                let inner: String = rest[2..2 + end].to_string();
                out.push_str("#strike[");
                out.push_str(&inline_to_typst(&inner));
                out.push(']');
                index += end + 4;
                continue;
            }
        }
        // 行内附件图片：与链接语法同形，需在 [ 链接分支之前拦截
        if rest.starts_with("![") {
            if let Some(label_end) = rest[2..].find("](") {
                if let Some(url_end_rel) = rest[label_end + 4..].find(')') {
                    let alt: String = rest[2..2 + label_end].to_string();
                    let source = &rest[label_end + 4..label_end + 4 + url_end_rel];
                    if let Some(id) = attachment_id_from_source(source) {
                        out.push_str(&format!("#box[image(\"assets/{}\", width: 38%)]", id));
                    } else {
                        // 外链图片无法注入字节，保留说明文字
                        out.push_str(&format!("#emph[图: {}]", inline_to_typst(&alt)));
                    }
                    index += label_end + 4 + url_end_rel + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("**") {
            if let Some(end) = rest[2..].find("**") {
                let inner: String = rest[2..2 + end].to_string();
                out.push('*');
                out.push_str(&inline_to_typst(&inner));
                out.push('*');
                index += end + 4;
                continue;
            }
        }
        if rest.starts_with('$') {
            if let Some(end) = rest[1..].find('$') {
                let formula: String = rest[1..1 + end].to_string();
                // KaTeX 与 typst math 语法不完全兼容，原文保留为等宽展示
                out.push_str(&format!(
                    "#raw(\"{}\", block: true)",
                    escape_typst_raw(&formula)
                ));
                index += end + 2;
                continue;
            }
        }
        if rest.starts_with('[') {
            if let Some(label_end) = rest.find(']') {
                if rest[label_end..].starts_with("](") {
                    if let Some(url_end_rel) = rest[label_end + 2..].find(')') {
                        let label: String = rest[1..label_end].to_string();
                        let url: String =
                            rest[label_end + 2..label_end + 2 + url_end_rel].to_string();
                        out.push_str(&format!(
                            "#link(\"{}\")[{}]",
                            escape_typst_raw(&url),
                            inline_to_typst(&label)
                        ));
                        index += label_end + 2 + url_end_rel + 1;
                        continue;
                    }
                }
            }
        }
        // 单字符斜体/普通文本：斜体标记按普通转义处理，避免误吞
        let c = chars[index];
        out.push_str(&escape_typst_text(&c.to_string()));
        index += 1;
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

fn flush_table(out: &mut String, rows: &mut Vec<Vec<String>>) {
    if rows.is_empty() {
        return;
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let mut cells = String::new();
    for row in rows.iter() {
        for column in 0..columns {
            let cell = row.get(column).cloned().unwrap_or_default();
            cells.push_str(&format!("[{}], ", inline_to_typst(&cell)));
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
pub fn markdown_to_typst(content: &str) -> String {
    let body = strip_markdown_frontmatter(content);
    let mut out = String::new();
    let mut in_fence = false;
    let mut table_rows: Vec<Vec<String>> = Vec::new();

    for line in body.lines() {
        let trimmed = line.trim_start();

        if trimmed.starts_with("```") {
            flush_table(&mut out, &mut table_rows);
            if in_fence {
                out.push_str("```\n");
            } else {
                let language = trimmed[3..].trim();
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
        flush_table(&mut out, &mut table_rows);

        // 标题（# 到 ######）
        if trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) {
                let rest = trimmed[level..].trim_start();
                out.push_str(&"=".repeat(level));
                out.push(' ');
                out.push_str(&inline_to_typst(rest));
                out.push('\n');
                continue;
            }
        }

        // 引用
        if let Some(rest) = trimmed.strip_prefix('>') {
            out.push_str(&format!("#quote[{}]\n", inline_to_typst(rest.trim())));
            continue;
        }

        // 整行图片（附件引用 → assets 注入路径）
        if trimmed.starts_with("![") && trimmed.ends_with(')') && trimmed.contains("](") {
            let rest = &trimmed[2..];
            if let Some(label_end) = rest.find("](") {
                let alt = &rest[..label_end];
                let source = rest[label_end + 2..].trim_end_matches(')');
                if let Some(id) = source
                    .to_ascii_lowercase()
                    .strip_prefix("attachment://")
                    .map(|_| attachment_id_from_source(source))
                    .flatten()
                {
                    out.push_str(&format!(
                        "#align(center)[#image(\"assets/{}\", width: 82%)]\n",
                        id
                    ));
                    if !alt.is_empty() {
                        out.push_str(&format!(
                            "#align(center)[#text(size: 9pt, fill: luma(130))[{}]]\n",
                            inline_to_typst(alt)
                        ));
                    }
                    continue;
                }
                // 外链图片无法注入字节，保留说明文字
                out.push_str(&format!("#emph[图: {}]\n", inline_to_typst(alt)));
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
            out.push_str(&inline_to_typst(rest));
            out.push('\n');
            continue;
        }
        let ordered: Vec<char> = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !ordered.is_empty() && trimmed[ordered.len()..].starts_with(". ") {
            let rest = &trimmed[ordered.len() + 2..];
            out.push_str(&nest_indent);
            out.push_str("+ ");
            out.push_str(&inline_to_typst(rest));
            out.push('\n');
            continue;
        }

        if trimmed.is_empty() {
            out.push('\n');
        } else {
            out.push_str(&inline_to_typst(trimmed));
            out.push('\n');
        }
    }
    flush_table(&mut out, &mut table_rows);
    if in_fence {
        out.push_str("```\n");
    }
    out
}

fn build_typst_source(title: &str, date: &str, body: &str) -> String {
    format!(
        r#"#set page(paper: "a4", margin: (x: 2.2cm, y: 2.6cm), numbering: "1")
#set text(font: ("Noto Sans SC", "Source Han Sans SC", "Microsoft YaHei", "PingFang SC", "Noto Sans CJK SC", "Helvetica", "Arial"), size: 11pt, lang: "zh", region: "cn")
#set par(justify: true, leading: 0.75em)
#align(center, text(size: 19pt, weight: 700)[{}])
#align(center, text(size: 9pt, fill: luma(130))[{}])
#v(0.9em)
#line(length: 100%, stroke: 0.6pt + luma(210))
#v(0.4em)
{}
"#,
        escape_typst_text(title),
        escape_typst_text(date),
        body
    )
}

/// 单篇笔记导出 PDF。
pub fn export_note_pdf_blocking(db: &DbState, item_id: &str, path: &str) -> Result<(), AppError> {
    let item = crate::repositories::item_repository::get_item(db, item_id)?;
    let content = item.content.clone();
    let title = item.title.clone();

    // 收集正文引用的附件字节，注入 typst 文件系统
    let mut assets: Vec<(String, std::borrow::Cow<'static, [u8]>)> = Vec::new();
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
        let file_path = match file_path {
            Some(path) => path,
            None => continue,
        };
        if let Ok(full) = resolve_safe_attachment_path(&data_dir, &file_path) {
            if let Ok(bytes) = std::fs::read(&full) {
                assets.push((
                    format!("assets/{}", reference),
                    std::borrow::Cow::Owned(bytes),
                ));
            }
        }
    }

    let body = markdown_to_typst(&content);
    let date = chrono::Local::now().format("%Y年%m月%d日").to_string();
    let source = build_typst_source(&title, &date, &body);

    let assets: Vec<(&str, Vec<u8>)> = assets
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.to_vec()))
        .collect();
    let engine = typst_as_lib::TypstEngine::builder()
        .main_file(source)
        .search_fonts_with(
            typst_as_lib::typst_kit_options::TypstKitFontOptions::default()
                .include_system_fonts(true),
        )
        .with_static_file_resolver(assets)
        .build();

    let compile_result = engine.compile();
    let document = compile_result
        .output
        .map_err(|error| AppError::Validation(format!("PDF 排版失败: {:?}", error)))?;
    let pdf = typst_pdf::pdf(&document, &Default::default())
        .map_err(|error| AppError::Validation(format!("PDF 生成失败: {:?}", error)))?;
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Io(e.to_string()))?;
        }
    }
    std::fs::write(path, pdf).map_err(|e| AppError::Io(e.to_string()))?;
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
        assert_eq!(inline_to_typst("`x = 1`"), "#raw(\"x = 1\")");
        assert_eq!(inline_to_typst("**重要**"), "*重要*");
        assert_eq!(
            inline_to_typst("[官网](https://example.com)"),
            "#link(\"https://example.com\")[官网]"
        );
        assert_eq!(inline_to_typst("$x^2$"), "#raw(\"x^2\", block: true)");
    }

    #[test]
    fn block_elements_convert_headings_lists_quotes_tables() {
        let markdown = "---\nstatus: done\n---\n# 标题\n\n- 甲项\n- 乙项\n\n1. 第一\n2. 第二\n\n> 引用内容\n\n| 列A | 列B |\n| --- | --- |\n| 1 | 2 |\n";
        let typst = markdown_to_typst(markdown);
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
        let typst = markdown_to_typst(markdown);
        assert!(typst.contains("```rust\nfn main() {}\n```"));
    }

    #[test]
    fn attachment_image_becomes_injected_asset() {
        let markdown = "![示意图](attachment://att-abc123)";
        let typst = markdown_to_typst(markdown);
        assert!(typst.contains("#image(\"assets/att-abc123\", width: 82%)"));
        assert!(typst.contains("示意图"));
    }

    #[test]
    fn strikethrough_converts_to_strike() {
        assert_eq!(inline_to_typst("~~过期~~"), "#strike[过期]");
        assert_eq!(
            inline_to_typst("前 ~~删 **粗** 除~~ 后"),
            "前 #strike[删 *粗* 除] 后"
        );
        // 未闭合的 ~~ 按普通文本转义，不误吞
        assert!(inline_to_typst("波浪~~线").contains("波浪"));
    }

    #[test]
    fn inline_attachment_image_becomes_boxed_image() {
        let typst = inline_to_typst("行内 ![小图](attachment://att-inline9) 继续文字");
        assert!(typst.contains("#box[image(\"assets/att-inline9\", width: 38%)]"));
        assert!(typst.contains("继续文字"));
        // 外链行内图片退化为文字说明
        let external = inline_to_typst("看 ![照片](https://example.com/a.png) 这里");
        assert!(external.contains("#emph[图: 照片]"));
        assert!(!external.contains("#image"));
    }

    #[test]
    fn nested_and_task_lists_keep_indentation() {
        let markdown = "- 甲项\n  - 子项A\n  - 子项B\n- 乙项\n\n- [ ] 待办\n- [x] 已办\n";
        let typst = markdown_to_typst(markdown);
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
        export_note_pdf_blocking(&db, &item.id, &path.to_string_lossy()).expect("export pdf");
        let bytes = std::fs::read(&path).expect("read pdf");
        assert!(bytes.len() > 1000);
        assert!(bytes.starts_with(b"%PDF"));
    }
}
