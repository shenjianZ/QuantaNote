use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::PathBuf;

use crate::db::DbState;
use crate::error::AppError;
use crate::repositories::data_io_repository;
use crate::services::storage_service;
use crate::utils::paths;

#[derive(Deserialize)]
pub struct MarkdownExportOptions {
    pub include_frontmatter: bool,
    pub include_attachments: bool,
}

#[derive(Serialize)]
pub struct MarkdownExportSummary {
    pub note_count: usize,
    pub attachment_count: usize,
}

const MAX_FILENAME_CHARS: usize = 80;
const MAX_ZIP_ENTRIES: usize = 20_000;

const ATTACHMENT_PROTOCOL: &str = "attachment://";

/// 保留 Unicode（含中文与全角标点）的文件名清洗：ASCII 侧白名单过滤（含 Windows 非法字符），
/// 非 ASCII 且非控制字符的字符（中文、全角标点等）直接保留。
/// 与 data_io_service::sanitize_path_component 不同，后者会删除全部中文字符，仅适合内部 id。
pub(crate) fn sanitize_markdown_filename(name: &str) -> String {
    let mut cleaned = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_control() {
            continue;
        }
        if c.is_ascii() {
            if c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.' | ' ' | '(' | ')' | '[' | ']' | '+' | ',')
            {
                cleaned.push(c);
            }
        } else {
            cleaned.push(c);
        }
    }
    // Windows 不允许文件名以点或空格结尾
    let trimmed = cleaned.trim().trim_end_matches('.').trim_end().to_string();
    let mut result = if trimmed.is_empty() {
        "未命名".to_string()
    } else {
        trimmed
    };
    if result.chars().count() > MAX_FILENAME_CHARS {
        result = result.chars().take(MAX_FILENAME_CHARS).collect();
    }
    result
}

fn line_has_yaml_key(line: &str) -> bool {
    let trimmed = line.trim_start();
    let mut seen_key_start = false;
    for c in trimmed.chars() {
        if c == ':' {
            return seen_key_start;
        }
        if !seen_key_start && (c.is_ascii_alphabetic() || c == '_') {
            seen_key_start = true;
            continue;
        }
        if seen_key_start && (c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '\t')) {
            continue;
        }
        return false;
    }
    false
}

/// 剥离 content 开头的 frontmatter；与前端 frontmatter.ts 的 FRONTMATTER_PATTERN + hasYamlKey 判定一致，
/// 非 frontmatter（首行 --- 后无 YAML 键）时原样返回。
pub(crate) fn strip_markdown_frontmatter(content: &str) -> &str {
    let body = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut cursor = 0usize;
    let mut header_has_key = false;
    for (index, line) in body.split_inclusive('\n').enumerate() {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if index == 0 {
            if trimmed != "---" {
                return content;
            }
        } else if trimmed == "---" {
            if header_has_key {
                return &body[cursor + line.len()..];
            }
            return content;
        } else if line_has_yaml_key(trimmed) {
            header_has_key = true;
        }
        cursor += line.len();
    }
    content
}

/// 非 note 类型通过 frontmatter 的 qn-type 字段保真，导入侧将来据此还原类型。
fn ensure_qn_type(content: &str, item_type: &str) -> String {
    if item_type == "note" || content.contains("\nqn-type:") || content.starts_with("qn-type:") {
        return content.to_string();
    }
    let marker = if content.starts_with("---\n") || content.starts_with("---\r\n") {
        // 已有 frontmatter：插入到首行 --- 之后
        let after_marker = &content[3..];
        format!("---\nqn-type: {}{}", item_type, after_marker)
    } else {
        format!("---\nqn-type: {}\n---\n\n{}", item_type, content)
    };
    marker
}

/// frontmatter 区内是否已有 tags 键（有则尊重原值，不覆盖）。
fn frontmatter_has_tags(content: &str) -> bool {
    content
        .strip_prefix('\u{FEFF}')
        .unwrap_or(content)
        .lines()
        .skip(1)
        .take_while(|line| line.trim_end_matches(['\r', '\n']) != "---")
        .any(|line| {
            let entry = line.trim_start();
            entry
                .split(':')
                .next()
                .map(|key| key.trim().eq_ignore_ascii_case("tags"))
                .unwrap_or(false)
        })
}

/// 导出时把标签写入 frontmatter `tags:` 列表（Obsidian 约定）。
/// 无标签不改内容；已有 tags 键不覆盖；无 frontmatter 时新建。
fn ensure_tags_field(content: &str, tags: &[String]) -> String {
    if tags.is_empty() || frontmatter_has_tags(content) {
        return content.to_string();
    }
    let mut list = String::from("tags:");
    for tag in tags {
        list.push_str(&format!("\n  - {}", tag));
    }
    if content.starts_with("---\n") || content.starts_with("---\r\n") {
        let after_marker = &content[3..];
        format!("---\n{}{}", list, after_marker)
    } else {
        format!("---\n{}\n---\n\n{}", list, content)
    }
}

/// frontmatter 中 `rag: false`（或 no/off/0/private，大小写不敏感）时返回 true，
/// 表示该笔记不参与全库问答检索（不索引、不出现在 AI 上下文）。与前端 frontmatter.ts 的 normalizeRagEnabled 对齐。
pub(crate) fn note_rag_disabled(content: &str) -> bool {
    let body = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut lines = body.split_inclusive('\n');
    let first = match lines.next() {
        Some(line) => line.trim_end_matches(['\r', '\n']),
        None => return false,
    };
    if first != "---" {
        return false;
    }
    for line in lines {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" {
            break;
        }
        let entry = trimmed.trim_start();
        let rest = match entry.strip_prefix("rag") {
            Some(rest) => rest,
            None => continue,
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let value = match rest.strip_prefix(':') {
            Some(value) => value,
            None => continue,
        };
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_lowercase();
        if matches!(
            value.as_str(),
            "false" | "no" | "off" | "0" | "private" | "\"false\""
        ) {
            return true;
        }
    }
    false
}

struct ExportedNote {
    filename: String,
    content: String,
}

/// 把正文中的 attachment:// 引用替换为 zip 内相对路径；引用的附件不存在时保留原引用。
fn rewrite_attachment_references(
    content: &str,
    attachment_paths: &HashMap<String, String>,
) -> (String, Vec<String>) {
    let mut used_ids = Vec::new();
    let mut result = String::with_capacity(content.len());
    let mut cursor = 0usize;
    let lower = content.to_ascii_lowercase();

    while let Some(offset) = lower[cursor..].find(ATTACHMENT_PROTOCOL) {
        let start = cursor + offset;
        result.push_str(&content[cursor..start]);
        let id_start = start + ATTACHMENT_PROTOCOL.len();
        let id_end = content[id_start..]
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '"' | '\'' | '?' | '#'))
            .map(|offset| id_start + offset)
            .unwrap_or(content.len());
        let raw_id = &content[id_start..id_end];
        let decoded = storage_service::decode_percent_component(raw_id);
        match attachment_paths.get(&decoded) {
            Some(zip_path) => {
                result.push_str(zip_path);
                used_ids.push(decoded);
            }
            None => {
                result.push_str(&content[start..id_end]);
            }
        }
        cursor = id_end.max(id_start);
    }
    result.push_str(&content[cursor.min(content.len())..]);
    (result, used_ids)
}

fn load_attachments_index(
    conn: &rusqlite::Connection,
) -> Result<HashMap<String, (String, String)>, AppError> {
    // id -> (filename, file_path)
    let mut stmt = conn
        .prepare("SELECT id, filename, file_path FROM attachments")
        .map_err(|e| AppError::Database(e.to_string()))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| AppError::Database(e.to_string()))?;
    let mut index = HashMap::new();
    for row in rows {
        let (id, filename, file_path) = row.map_err(|e| AppError::Database(e.to_string()))?;
        index.insert(id, (filename, file_path));
    }
    Ok(index)
}

pub fn export_markdown_zip(
    db: &DbState,
    path: &str,
    options: &MarkdownExportOptions,
    item_ids: Option<&[String]>,
) -> Result<MarkdownExportSummary, AppError> {
    let dest = PathBuf::from(path);
    if dest.as_os_str().is_empty() {
        return Err(AppError::Validation("导出路径无效".to_string()));
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Io(e.to_string()))?;
        }
    }

    let conn = db
        .conn
        .lock()
        .map_err(|e| AppError::Database(e.to_string()))?;
    let all_items = data_io_repository::query_items_json(&conn)?;
    let live_items: Vec<serde_json::Value> = all_items
        .into_iter()
        .filter(|row| row["deleted_at"].is_null())
        .filter(|row| match item_ids {
            // 批量导出：仅保留指定笔记
            Some(ids) => row["id"]
                .as_str()
                .map(|id| ids.iter().any(|want| want == id))
                .unwrap_or(false),
            None => true,
        })
        .collect();
    let attachments_index = if options.include_attachments {
        load_attachments_index(&conn)?
    } else {
        HashMap::new()
    };
    // item_id → 标签名列表（导出时写入 frontmatter tags:，Obsidian 约定）
    let mut item_tags: HashMap<String, Vec<String>> = HashMap::new();
    if options.include_frontmatter {
        let mut stmt = conn
            .prepare(
                "SELECT it.item_id, t.name FROM item_tags it
                 JOIN tags t ON t.id = it.tag_id
                 ORDER BY t.name",
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| AppError::Database(e.to_string()))?;
        for row in rows {
            let (item_id, name) = row.map_err(|e| AppError::Database(e.to_string()))?;
            item_tags.entry(item_id).or_default().push(name);
        }
    }
    drop(conn);

    let data_dir = paths::quantanote_dir();

    // 先为每个被引用的附件分配 zip 内路径（文件名保留 Unicode，id 前缀防重名）
    let mut attachment_zip_paths: HashMap<String, String> = HashMap::new();
    if options.include_attachments {
        let mut used_names: HashSet<String> = HashSet::new();
        let mut referenced: HashSet<String> = HashSet::new();
        for row in &live_items {
            let content = row["content"].as_str().unwrap_or_default();
            for id in storage_service::collect_attachment_references(content) {
                referenced.insert(id);
            }
        }
        for id in referenced {
            if let Some((filename, _)) = attachments_index.get(&id) {
                let base = sanitize_markdown_filename(filename);
                let short_id: String = id.chars().take(8).collect();
                let mut name = format!("attachments/{}", base);
                if !used_names.insert(name.clone()) {
                    name = format!("attachments/{}-{}", base, short_id);
                    used_names.insert(name.clone());
                }
                attachment_zip_paths.insert(id, name);
            }
        }
    }

    // 生成每篇笔记的导出内容
    let mut used_filenames: HashSet<String> = HashSet::new();
    let mut notes: Vec<ExportedNote> = Vec::with_capacity(live_items.len());
    for row in &live_items {
        let id = row["id"].as_str().unwrap_or_default().to_string();
        let title = row["title"].as_str().unwrap_or_default().to_string();
        let item_type = row["item_type"].as_str().unwrap_or("note").to_string();
        let content = row["content"].as_str().unwrap_or_default().to_string();

        let base = sanitize_markdown_filename(&title);
        let short_id: String = id.chars().take(4).collect();
        let mut filename = format!("{}.md", base);
        if !used_filenames.insert(filename.clone()) {
            filename = format!("{}-{}.md", base, short_id);
            used_filenames.insert(filename.clone());
        }

        let prepared = if options.include_frontmatter {
            let tags = item_tags.get(&id).cloned().unwrap_or_default();
            ensure_tags_field(&ensure_qn_type(&content, &item_type), &tags)
        } else {
            strip_markdown_frontmatter(&content).to_string()
        };
        let (rewritten, _) = rewrite_attachment_references(&prepared, &attachment_zip_paths);
        notes.push(ExportedNote {
            filename,
            content: rewritten,
        });
    }

    if notes.len() + attachment_zip_paths.len() > MAX_ZIP_ENTRIES {
        return Err(AppError::Validation("导出内容条目过多".to_string()));
    }

    let file = std::fs::File::create(&dest).map_err(|e| AppError::Io(e.to_string()))?;
    let mut zip = zip::ZipWriter::new(file);
    let zip_options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let mut attachment_count = 0usize;
    for note in &notes {
        zip.start_file(note.filename.as_str(), zip_options)
            .map_err(|e| AppError::Io(e.to_string()))?;
        zip.write_all(note.content.as_bytes())
            .map_err(|e| AppError::Io(e.to_string()))?;
    }
    for (id, zip_path) in &attachment_zip_paths {
        let (_, file_path) = match attachments_index.get(id) {
            Some(entry) => entry,
            None => continue,
        };
        let source =
            crate::services::data_io_service::resolve_safe_attachment_path(&data_dir, file_path);
        let source = match source {
            Ok(source) => source,
            Err(_) => continue, // 附件物理文件缺失/路径异常时跳过文件本体，正文引用已在此时保留原样
        };
        if !source.is_file() {
            continue;
        }
        zip.start_file(zip_path.as_str(), zip_options)
            .map_err(|e| AppError::Io(e.to_string()))?;
        std::fs::File::open(&source)
            .and_then(|mut f| std::io::copy(&mut f, &mut zip))
            .map_err(|e| AppError::Io(e.to_string()))?;
        attachment_count += 1;
    }

    zip.finish().map_err(|e| AppError::Io(e.to_string()))?;

    Ok(MarkdownExportSummary {
        note_count: notes.len(),
        attachment_count,
    })
}

pub fn export_markdown_zip_to_default(
    db: &DbState,
    options: &MarkdownExportOptions,
) -> Result<String, AppError> {
    let exports_dir = paths::quantanote_dir().join("exports");
    std::fs::create_dir_all(&exports_dir).map_err(|e| AppError::Io(e.to_string()))?;
    let path = exports_dir.join(format!(
        "quantanote-markdown-{}.zip",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    export_markdown_zip(db, &path.to_string_lossy(), options, None)?;
    Ok(path.to_string_lossy().to_string())
}

/// 单篇笔记导出 Markdown 文件：附件复制到 `<md 同名>_assets/` 目录并重写正文引用，
/// 使导出的 .md 脱离本机数据目录后图片仍可显示（与整库 ZIP 行为一致）。
/// 无附件引用时不创建 assets 目录；附件物理文件缺失时跳过该文件、引用保留原样。
pub fn export_note_markdown(
    db: &DbState,
    item_id: &str,
    md_path: &str,
    include_frontmatter: bool,
) -> Result<MarkdownExportSummary, AppError> {
    let dest = PathBuf::from(md_path);
    if dest.as_os_str().is_empty() {
        return Err(AppError::Validation("导出路径无效".to_string()));
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| AppError::Io(e.to_string()))?;
        }
    }

    let (item_type, content) = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        conn.query_row(
            "SELECT item_type, COALESCE(content, '') FROM items WHERE id = ?1 AND deleted_at IS NULL",
            rusqlite::params![item_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(|e| AppError::Database(format!("笔记不存在或已删除: {}", e)))?
    };

    let prepared = if include_frontmatter {
        ensure_qn_type(&content, &item_type)
    } else {
        strip_markdown_frontmatter(&content).to_string()
    };

    // 无附件引用：直接写 md，不建 assets 目录
    let referenced: HashSet<String> = storage_service::collect_attachment_references(&prepared)
        .into_iter()
        .collect();
    if referenced.is_empty() {
        std::fs::write(&dest, prepared.as_bytes()).map_err(|e| AppError::Io(e.to_string()))?;
        return Ok(MarkdownExportSummary {
            note_count: 1,
            attachment_count: 0,
        });
    }

    let attachments_index = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| AppError::Database(e.to_string()))?;
        load_attachments_index(&conn)?
    };
    let data_dir = paths::quantanote_dir();

    // assets 目录与 .md 同级：<md 文件名去扩展名>_assets
    let stem = dest.file_stem().and_then(|s| s.to_str()).unwrap_or("note");
    let assets_dir_name = format!("{}_assets", sanitize_markdown_filename(stem));
    let assets_dir = dest
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join(&assets_dir_name);
    std::fs::create_dir_all(&assets_dir).map_err(|e| AppError::Io(e.to_string()))?;

    let mut attachment_paths: HashMap<String, String> = HashMap::new();
    let mut used_names: HashSet<String> = HashSet::new();
    let mut attachment_count = 0usize;
    for id in referenced {
        let Some((filename, file_path)) = attachments_index.get(&id) else {
            continue;
        };
        let base = sanitize_markdown_filename(filename);
        let short_id: String = id.chars().take(8).collect();
        let mut name = base.clone();
        if !used_names.insert(name.clone()) {
            name = format!("{}-{}", base, short_id);
            used_names.insert(name.clone());
        }
        let source =
            crate::services::data_io_service::resolve_safe_attachment_path(&data_dir, file_path);
        let source = match source {
            Ok(source) => source,
            Err(_) => continue, // 附件记录存在但路径异常：跳过文件，引用保留原样
        };
        if !source.is_file() {
            continue;
        }
        if std::fs::copy(&source, assets_dir.join(&name)).is_ok() {
            attachment_count += 1;
            attachment_paths.insert(id, format!("{}/{}", assets_dir_name, name));
        }
    }

    let (rewritten, _) = rewrite_attachment_references(&prepared, &attachment_paths);
    std::fs::write(&dest, rewritten.as_bytes()).map_err(|e| AppError::Io(e.to_string()))?;
    Ok(MarkdownExportSummary {
        note_count: 1,
        attachment_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{lock_test_data_dir, test_db, unique_temp_dir};

    fn service_db() -> (crate::db::DbState, std::sync::MutexGuard<'static, ()>) {
        let data_dir = unique_temp_dir("markdown-io");
        let guard = lock_test_data_dir(&data_dir);
        let db = test_db();
        (db, guard)
    }

    #[test]
    fn sanitize_filename_keeps_unicode_and_filters_illegal_chars() {
        assert_eq!(
            sanitize_markdown_filename("项目 笔记（一）"),
            "项目 笔记（一）"
        );
        assert_eq!(
            sanitize_markdown_filename("a<b>c:d\"e/f\\g|h?i*j"),
            "abcdefghij"
        );
        assert_eq!(sanitize_markdown_filename("   "), "未命名");
        assert_eq!(sanitize_markdown_filename("结尾点..."), "结尾点");
        let long: String = "字".repeat(120);
        assert_eq!(
            sanitize_markdown_filename(&long).chars().count(),
            MAX_FILENAME_CHARS
        );
    }

    #[test]
    fn strip_frontmatter_variants() {
        let with_fm = "---\nstatus: \"inbox\"\npriority: high\n---\n正文";
        assert_eq!(strip_markdown_frontmatter(with_fm), "正文");
        let no_key = "---\n这不是YAML\n---\n正文";
        assert_eq!(strip_markdown_frontmatter(no_key), no_key);
        let plain = "普通正文";
        assert_eq!(strip_markdown_frontmatter(plain), plain);
        let with_bom = "\u{FEFF}---\nstatus: done\n---\n正文";
        assert_eq!(strip_markdown_frontmatter(with_bom), "正文");
    }

    #[test]
    fn note_rag_disabled_parses_rag_flag() {
        // 显式关闭（多种写法）
        for content in [
            "---\nrag: false\n---\n正文",
            "---\nstatus: inbox\nrag: false\n---\n正文",
            "---\nrag: \"false\"\n---\n正文",
            "---\nrag: no\n---\n正文",
            "---\nrag: PRIVATE\n---\n正文",
        ] {
            assert!(note_rag_disabled(content), "应识别为排除: {}", content);
        }
        // 未标记 / 显式开启 / 非 frontmatter / rag 出现在正文
        for content in [
            "普通正文",
            "---\nstatus: inbox\n---\n正文",
            "---\nrag: true\n---\n正文",
            "---\n这不是YAML\n---\nrag: false",
            "正文里出现 rag: false 不算数",
        ] {
            assert!(!note_rag_disabled(content), "不应识别为排除: {}", content);
        }
    }

    #[test]
    fn ensure_qn_type_inserts_into_existing_frontmatter() {
        let content = "---\nstatus: inbox\n---\n正文";
        let result = ensure_qn_type(content, "link");
        assert!(result.starts_with("---\nqn-type: link\n"));
        assert!(result.contains("status: inbox"));
        let plain = "正文";
        let result = ensure_qn_type(plain, "code");
        assert_eq!(result, "---\nqn-type: code\n---\n\n正文");
        let note = ensure_qn_type("正文", "note");
        assert_eq!(note, "正文");
    }

    #[test]
    fn rewrite_references_replaces_known_attachments_only() {
        let mut paths = HashMap::new();
        paths.insert(
            "att-12345678".to_string(),
            "attachments/图片.png".to_string(),
        );
        let content =
            "![图](attachment://att-12345678#qn-width=800) 和 [缺失](attachment://att-missing)";
        let (result, used) = rewrite_attachment_references(content, &paths);
        assert!(result.contains("](attachments/图片.png#qn-width=800)"));
        assert!(result.contains("(attachment://att-missing)"));
        assert_eq!(used, vec!["att-12345678".to_string()]);
    }

    #[test]
    fn export_zip_rewrites_attachments_and_skips_trash() {
        let (db, _guard) = service_db();
        let item = crate::services::item_service::create_item(
            &db,
            "中文笔记 标题".to_string(),
            "note".to_string(),
            Some("---\nstatus: inbox\n---\n正文 ![图](attachment://att-replaced)".to_string()),
        )
        .expect("create item");

        // 直接写入附件记录与物理文件，绕过 add_attachment 对 50MB 上限外的依赖
        {
            let conn = db.conn.lock().unwrap();
            let source_dir = unique_temp_dir("markdown-io-src");
            let source = source_dir.join("图.png");
            std::fs::write(&source, b"png-bytes").expect("write attachment");
            let stored = attachment_repository_add_for_test(&conn, &item.id, &source);
            let _ = stored;
        }

        crate::services::item_service::create_item(
            &db,
            "回收站笔记".to_string(),
            "note".to_string(),
            None,
        )
        .expect("create trash item");
        // 将第二篇移入回收站
        {
            let conn = db.conn.lock().unwrap();
            let id: String = conn
                .query_row(
                    "SELECT id FROM items WHERE title = '回收站笔记'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            conn.execute(
                "UPDATE items SET deleted_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                rusqlite::params![id],
            )
            .unwrap();
        }

        let out_dir = unique_temp_dir("markdown-io-out");
        let zip_path = out_dir.join("export.zip");
        let summary = export_markdown_zip(
            &db,
            &zip_path.to_string_lossy(),
            &MarkdownExportOptions {
                include_frontmatter: true,
                include_attachments: true,
            },
            None,
        )
        .expect("export zip");

        assert_eq!(summary.note_count, 1);
        assert_eq!(summary.attachment_count, 1);

        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        assert!(names.contains(&"中文笔记 标题.md".to_string()));
        assert!(!names.iter().any(|name| name.contains("回收站")));
        assert_eq!(
            names
                .iter()
                .filter(|n| n.starts_with("attachments/"))
                .count(),
            1
        );

        let mut entry = archive.by_name("中文笔记 标题.md").unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        let content = String::from_utf8(bytes).unwrap();
        assert!(content.starts_with("---\nstatus: inbox\n---\n正文"));
        assert!(content.contains("](attachments/"));
        assert!(!content.contains("attachment://att-replaced"));

        // 剥离 frontmatter 模式
        let plain_path = out_dir.join("plain.zip");
        export_markdown_zip(
            &db,
            &plain_path.to_string_lossy(),
            &MarkdownExportOptions {
                include_frontmatter: false,
                include_attachments: true,
            },
            None,
        )
        .expect("export plain");
        let file = std::fs::File::open(&plain_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut entry = archive.by_name("中文笔记 标题.md").unwrap();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        let content = String::from_utf8(bytes).unwrap();
        assert!(content.starts_with("正文"));
    }

    #[test]
    fn ensure_tags_field_writes_and_respects_existing() {
        // 无标签：不改内容
        assert_eq!(ensure_tags_field("正文", &[]), "正文");
        // 无 frontmatter：新建
        assert_eq!(
            ensure_tags_field("正文", &["工作".to_string(), "灵感".to_string()]),
            "---\ntags:\n  - 工作\n  - 灵感\n---\n\n正文"
        );
        // 已有 frontmatter 无 tags：插入
        let content = "---\nstatus: done\n---\n正文";
        assert_eq!(
            ensure_tags_field(content, &["工作".to_string()]),
            "---\ntags:\n  - 工作\nstatus: done\n---\n正文"
        );
        // 已有 tags 键：尊重原值不覆盖
        let with_tags = "---\ntags:\n  - 原\n---\n正文";
        assert_eq!(ensure_tags_field(with_tags, &["新".to_string()]), with_tags);
    }

    #[test]
    fn export_zip_writes_tags_into_frontmatter() {
        let (db, _guard) = service_db();
        let tagged = crate::services::item_service::create_item(
            &db,
            "带标签笔记".to_string(),
            "note".to_string(),
            Some("正文".to_string()),
        )
        .expect("create item");
        // set_item_tags 要求标签已存在，先创建
        crate::repositories::tag_repository::create_tag(&db, "工作", "cyan").expect("create tag");
        crate::repositories::tag_repository::create_tag(&db, "灵感", "amber").expect("create tag");
        crate::repositories::tag_repository::set_item_tags(
            &db,
            &tagged.id,
            vec!["工作".to_string(), "灵感".to_string()],
        )
        .expect("set tags");
        // 已有自定义 tags 的笔记不被覆盖
        let custom = crate::services::item_service::create_item(
            &db,
            "自定义tags笔记".to_string(),
            "note".to_string(),
            Some("---\ntags:\n  - 原\n---\n正文".to_string()),
        )
        .expect("create custom");
        crate::repositories::tag_repository::set_item_tags(
            &db,
            &custom.id,
            vec!["工作".to_string()],
        )
        .expect("set tags");

        let out_dir = unique_temp_dir("markdown-io-tags");
        let zip_path = out_dir.join("tags.zip");
        export_markdown_zip(
            &db,
            &zip_path.to_string_lossy(),
            &MarkdownExportOptions {
                include_frontmatter: true,
                include_attachments: false,
            },
            None,
        )
        .expect("export");

        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut read_entry = |name: &str| -> String {
            let mut entry = archive.by_name(name).unwrap();
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
            String::from_utf8(bytes).unwrap()
        };
        let tagged_content = read_entry("带标签笔记.md");
        assert!(tagged_content.contains("tags:\n  - 工作\n  - 灵感"));
        let custom_content = read_entry("自定义tags笔记.md");
        assert!(custom_content.contains("  - 原"));
        assert!(!custom_content.contains("  - 工作"));
    }

    #[test]
    fn export_zip_dedupes_same_title_filenames() {
        let (db, _guard) = service_db();
        crate::services::item_service::create_item(
            &db,
            "同名".to_string(),
            "note".to_string(),
            None,
        )
        .unwrap();
        crate::services::item_service::create_item(
            &db,
            "同名".to_string(),
            "note".to_string(),
            None,
        )
        .unwrap();

        let out_dir = unique_temp_dir("markdown-io-dup");
        let zip_path = out_dir.join("dup.zip");
        let summary = export_markdown_zip(
            &db,
            &zip_path.to_string_lossy(),
            &MarkdownExportOptions {
                include_frontmatter: false,
                include_attachments: false,
            },
            None,
        )
        .expect("export");

        assert_eq!(summary.note_count, 2);
        let file = std::fs::File::open(&zip_path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_string).collect();
        assert_eq!(names.iter().filter(|n| n.ends_with(".md")).count(), 2);
        assert!(names.contains(&"同名.md".to_string()));
        assert!(names.iter().any(|n| n.starts_with("同名-")));
    }

    /// 测试辅助：写入附件 DB 记录并把物理文件复制到数据目录。
    fn attachment_repository_add_for_test(
        conn: &rusqlite::Connection,
        item_id: &str,
        source: &std::path::Path,
    ) -> String {
        let id = "att-replaced".to_string();
        let relative = format!("attachments/{}/{}", item_id, "图.png");
        let dest = paths::quantanote_dir().join(&relative);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(source, &dest).unwrap();
        conn.execute(
            "INSERT INTO attachments (id, item_id, filename, file_path, mime_type, file_size, content_hash, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id,
                item_id,
                "图.png",
                relative.replace('\\', "/"),
                "image/png",
                std::fs::metadata(source).unwrap().len(),
                "",
                "2026-01-01T00:00:00Z"
            ],
        )
        .unwrap();
        id
    }

    #[test]
    fn export_note_markdown_writes_assets_and_rewrites() {
        let (db, _guard) = service_db();
        let item = crate::services::item_service::create_item(
            &db,
            "单篇导出 笔记".to_string(),
            "note".to_string(),
            Some("---\nstatus: inbox\n---\n正文 ![图](attachment://att-replaced)".to_string()),
        )
        .expect("create item");
        {
            let conn = db.conn.lock().unwrap();
            let source_dir = unique_temp_dir("markdown-io-src");
            let source = source_dir.join("图.png");
            std::fs::write(&source, b"png-bytes").expect("write attachment");
            let _ = attachment_repository_add_for_test(&conn, &item.id, &source);
        }

        let out_dir = unique_temp_dir("markdown-io-note");
        let md_path = out_dir.join("单篇导出 笔记.md");
        let summary =
            export_note_markdown(&db, &item.id, &md_path.to_string_lossy(), true).expect("export");

        assert_eq!(summary.note_count, 1);
        assert_eq!(summary.attachment_count, 1);
        let content = std::fs::read_to_string(&md_path).unwrap();
        assert!(content.starts_with("---\nstatus: inbox\n---\n正文"));
        assert!(content.contains("](单篇导出 笔记_assets/"));
        assert!(!content.contains("attachment://att-replaced"));
        assert!(md_path
            .parent()
            .unwrap()
            .join("单篇导出 笔记_assets/图.png")
            .is_file());
    }

    #[test]
    fn export_note_markdown_without_attachments_skips_assets_dir() {
        let (db, _guard) = service_db();
        let item = crate::services::item_service::create_item(
            &db,
            "纯文本笔记".to_string(),
            "note".to_string(),
            Some("没有附件的正文".to_string()),
        )
        .expect("create item");

        let out_dir = unique_temp_dir("markdown-io-note");
        let md_path = out_dir.join("纯文本笔记.md");
        let summary =
            export_note_markdown(&db, &item.id, &md_path.to_string_lossy(), false).expect("export");

        assert_eq!(summary.note_count, 1);
        assert_eq!(summary.attachment_count, 0);
        assert_eq!(std::fs::read_to_string(&md_path).unwrap(), "没有附件的正文");
        // 无附件时不创建 assets 目录
        assert!(!md_path.parent().unwrap().join("纯文本笔记_assets").exists());
    }
}
