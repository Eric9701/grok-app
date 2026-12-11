//! One compile of a knowledge-base source.
//!
//! The live path is this module. `force` only bypasses the fingerprint skip.
//! A compile that runs overwrites wiki pages, so a changed session rollup can
//! update pages that were written last time. Each library has one lock.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::complete::WikiUsage;
use super::gate::{self, WikiPageInput};
use super::session_config::{self, WikiPrompts};
use super::usage;

const LOCKED_ANALYSIS_RULES: &str =
    "Reply with text only. Do not call tools. Do not create or edit files.";

const LOCKED_GENERATION_RULES: &str = "\
Reply with text only. Do not call tools. Do not create or edit files.
The entire reply is one or more FILE blocks and nothing else. No introduction.
Each page must use this exact fence:
---FILE: wiki/concepts/example.md---
page body
---END FILE---
Paths stay under wiki/ and end in .md.
Do not emit wiki/index.md, wiki/overview.md, or wiki/log.md.
Each page starts with frontmatter containing title, type, updated (YYYY-MM-DD), status (active or stale), projects, sources (the raw source path), and related.
When the source contains a project-keys list, copy those values into projects. Do not store secrets.
In the body, link an existing page as [[concepts/name]], using its path under wiki/ without the wiki/ prefix or .md.";

const OVERVIEW_RECENT_START: &str = "<!-- llm-wiki:recent-start -->";
const OVERVIEW_RECENT_END: &str = "<!-- llm-wiki:recent-end -->";
const RECENT_HEADING: &str = "## Recently Updated";

pub const INGEST_STAGE_EVENT: &str = "wiki://ingest-stage";
pub const INGEST_FINISHED_EVENT: &str = "wiki://ingest-finished";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReply {
    pub text: String,
    pub usage: Option<WikiUsage>,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IngestResult {
    pub skipped: bool,
    pub written: Vec<String>,
    pub usage: Option<WikiUsage>,
    pub model_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StageEvent {
    project: String,
    source: String,
    stage: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FinishedEvent {
    project: String,
    source: String,
    skipped: bool,
    written: Vec<String>,
    total_tokens: Option<u64>,
    model_id: String,
    error: String,
}

#[derive(Debug)]
struct Slot {
    running: Mutex<bool>,
}

static SLOTS: OnceLock<Mutex<HashMap<String, Arc<Slot>>>> = OnceLock::new();

#[derive(Debug)]
pub struct IngestGuard {
    slot: Arc<Slot>,
}

impl Drop for IngestGuard {
    fn drop(&mut self) {
        if let Ok(mut running) = self.slot.running.lock() {
            *running = false;
        }
    }
}

fn slots() -> &'static Mutex<HashMap<String, Arc<Slot>>> {
    SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn slot_for(project: &str) -> Arc<Slot> {
    let key = project.trim().to_string();
    let mut map = slots().lock().unwrap_or_else(|err| err.into_inner());
    map.entry(key)
        .or_insert_with(|| {
            Arc::new(Slot {
                running: Mutex::new(false),
            })
        })
        .clone()
}

pub fn is_busy(project: &str) -> bool {
    let slot = slot_for(project);
    let running = slot.running.lock().unwrap_or_else(|err| err.into_inner());
    *running
}

pub fn try_acquire(project: &str) -> Result<IngestGuard, String> {
    let slot = slot_for(project);
    let mut running = slot.running.lock().unwrap_or_else(|err| err.into_inner());
    if *running {
        return Err("wiki_ingest_busy".into());
    }
    *running = true;
    drop(running);
    Ok(IngestGuard { slot })
}

pub fn prompt_revision(prompts: &WikiPrompts) -> String {
    let text = format!(
        "{}\n\0{}\n\0{}",
        prompts.digest, prompts.analyze, prompts.generate
    );
    let mut hash: u32 = 2_166_136_261;
    for unit in text.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(16_777_619);
    }
    format!("{hash:x}")
}

pub fn cache_token(fingerprint: &str, revision: &str) -> String {
    format!("{fingerprint}:{revision}")
}

pub fn ingest_with_cli(
    app: &AppHandle,
    project: &str,
    source: &str,
    force: bool,
    complete: impl FnMut(&str) -> Result<ModelReply, String>,
) -> Result<IngestResult, String> {
    let prompts = session_config::load_prompts(Path::new(project)).unwrap_or_default();
    let project_key = project.to_string();
    let source_key = source.to_string();
    let app_stage = app.clone();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_ingest(
            Path::new(project),
            source,
            force,
            &prompts,
            complete,
            |stage| {
                let _ = app_stage.emit(
                    INGEST_STAGE_EVENT,
                    StageEvent {
                        project: project_key.clone(),
                        source: source_key.clone(),
                        stage: stage.to_string(),
                    },
                );
            },
        )
    }));
    let outcome = match outcome {
        Ok(result) => result,
        Err(_) => Err("wiki_ingest_panic".into()),
    };
    if let Ok(result) = &outcome {
        if !result.skipped {
            let reported = result.usage.is_some();
            let usage = result.usage.clone().unwrap_or(WikiUsage {
                input_tokens: 0,
                output_tokens: 0,
                total_tokens: 0,
            });
            let _ = super::sessions::note_extracted(Path::new(project), source);
            let _ = usage::append(
                Path::new(project),
                source,
                &result.model_id,
                usage.input_tokens,
                usage.output_tokens,
                usage.total_tokens,
                reported,
            );
        }
    }
    emit_finished(app, project, source, &outcome);
    outcome
}

fn emit_finished(
    app: &AppHandle,
    project: &str,
    source: &str,
    outcome: &Result<IngestResult, String>,
) {
    let event = match outcome {
        Ok(result) => FinishedEvent {
            project: project.to_string(),
            source: source.to_string(),
            skipped: result.skipped,
            written: result.written.clone(),
            total_tokens: result.usage.as_ref().map(|usage| usage.total_tokens),
            model_id: result.model_id.clone(),
            error: String::new(),
        },
        Err(err) => FinishedEvent {
            project: project.to_string(),
            source: source.to_string(),
            skipped: false,
            written: Vec::new(),
            total_tokens: None,
            model_id: String::new(),
            error: err.clone(),
        },
    };
    let _ = app.emit(INGEST_FINISHED_EVENT, event);
}

pub fn run_ingest(
    project: &Path,
    source_path: &str,
    force: bool,
    prompts: &WikiPrompts,
    mut complete: impl FnMut(&str) -> Result<ModelReply, String>,
    mut on_stage: impl FnMut(&str),
) -> Result<IngestResult, String> {
    let fingerprint = gate::fingerprint(project, source_path)?;
    let token = cache_token(&fingerprint, &prompt_revision(prompts));
    let cached = gate::cache_get(project, source_path)?;
    if !force && cached.as_deref() == Some(token.as_str()) {
        return Ok(IngestResult {
            skipped: true,
            written: Vec::new(),
            usage: None,
            model_id: String::new(),
        });
    }
    on_stage("read");
    let schema = read_guide(project, "schema.md", "wiki/schema.md")?;
    let purpose = read_guide(project, "purpose.md", "wiki/purpose.md")?;
    let index = read_optional(project, "wiki/index.md")?;
    let source = read_optional(project, source_path)?;
    on_stage("analyze");
    let analysis = complete(&build_analysis_prompt(
        source_path,
        &source,
        &schema,
        &purpose,
        &index,
        &prompts.analyze,
    ))?;
    on_stage("generate");
    let mut generated = complete(&build_generation_prompt(
        source_path,
        &source,
        &schema,
        &analysis.text,
        &prompts.generate,
    ))?;
    let mut pages = parse_file_blocks(&generated.text);
    if pages.is_empty() {
        let repaired = complete(&build_repair_prompt(source_path, &generated.text))?;
        let repaired_pages = parse_file_blocks(&repaired.text);
        if !repaired_pages.is_empty() {
            generated.text = repaired.text;
            pages = repaired_pages;
        }
        generated.usage = add_usage(generated.usage, repaired.usage);
        if generated.model_id.is_empty() {
            generated.model_id = repaired.model_id;
        }
    }
    pages.retain(|page| !is_aggregate_wiki_path(&page.path));
    if pages.is_empty() {
        if let Some(page) = fallback_wiki_page(source_path, &generated.text) {
            pages.push(page);
        }
    }
    if pages.is_empty() {
        return Err("wiki_no_pages".into());
    }
    let mut seen = Vec::new();
    for page in &pages {
        if !page_path_ok(&page.path) {
            return Err("wiki_path".into());
        }
        if seen.iter().any(|path: &String| path == &page.path) {
            return Err("wiki_duplicate".into());
        }
        seen.push(page.path.clone());
    }
    on_stage("write");
    let inputs: Vec<WikiPageInput> = pages
        .iter()
        .map(|page| WikiPageInput {
            path: page.path.clone(),
            content: page.content.clone(),
        })
        .collect();
    let written = gate::write_pages(project, &inputs, true)?;
    let kept: Vec<Page> = pages
        .into_iter()
        .filter(|page| written.iter().any(|path| path == &page.path))
        .collect();
    write_aggregates(project, source_path, &kept)?;
    let fallback = format!("wiki/sources/{}.md", source_stem(source_path));
    if !written.iter().any(|path| path == &fallback) {
        let _ = gate::remove_page(project, &fallback);
    }
    gate::cache_put(project, source_path, &token)?;
    Ok(IngestResult {
        skipped: false,
        written,
        usage: add_usage(analysis.usage, generated.usage),
        model_id: if generated.model_id.is_empty() {
            analysis.model_id
        } else {
            generated.model_id
        },
    })
}

struct Page {
    path: String,
    content: String,
}

fn read_guide(project: &Path, root_path: &str, wiki_path: &str) -> Result<String, String> {
    let root = read_optional(project, root_path)?;
    if !root.trim().is_empty() {
        return Ok(root);
    }
    read_optional(project, wiki_path)
}

fn read_optional(project: &Path, rel: &str) -> Result<String, String> {
    match gate::read(project, rel) {
        Ok(text) => Ok(text.content),
        Err(err) if err.contains("wiki_missing") => Ok(String::new()),
        Err(err) => Err(err),
    }
}

fn build_analysis_prompt(
    source_path: &str,
    source: &str,
    schema: &str,
    purpose: &str,
    index: &str,
    instruction: &str,
) -> String {
    let purpose = if purpose.is_empty() {
        "(none)"
    } else {
        purpose
    };
    let schema = if schema.is_empty() { "(none)" } else { schema };
    let index = if index.is_empty() { "(none)" } else { index };
    let custom = instruction.trim();
    let body = if custom.is_empty() {
        format!(
            "You analyze one source for a wiki. Reply with text only. Do not create or edit files.\n\nPurpose:\n{purpose}\n\nSchema:\n{schema}\n\nIndex:\n{index}\n\nSource path: {source_path}\n{source}"
        )
    } else {
        fill_prompt(
            custom,
            &[
                ("purpose", purpose),
                ("schema", schema),
                ("index", index),
                ("sourcePath", source_path),
                ("source", source),
            ],
            &["purpose", "schema", "index", "sourcePath", "source"],
        )
    };
    format!("{body}\n\n{LOCKED_ANALYSIS_RULES}")
}

fn build_generation_prompt(
    source_path: &str,
    source: &str,
    schema: &str,
    analysis: &str,
    instruction: &str,
) -> String {
    let schema = if schema.is_empty() { "(none)" } else { schema };
    let custom = instruction.trim();
    let body = if custom.is_empty() {
        format!(
            "Write wiki pages from the analysis. Reply with text only. Do not call tools. Do not create or edit files.\nThe entire reply is one or more FILE blocks and nothing else. No introduction.\nEach page must use this exact fence:\n---FILE: wiki/concepts/example.md---\npage body\n---END FILE---\nPaths stay under wiki/ and end in .md.\nDo not emit wiki/index.md, wiki/overview.md, or wiki/log.md.\nEach page starts with frontmatter containing title, type, updated (YYYY-MM-DD), status (active or stale), projects, sources (the raw source path), and related.
When the source contains a project-keys list, copy those values into projects. Do not store secrets.\nIn the body, link an existing page as [[concepts/name]], using its path under wiki/ without the wiki/ prefix or .md.\n\nSchema:\n{schema}\n\nAnalysis:\n{analysis}\n\nSource path: {source_path}\n{source}"
        )
    } else {
        fill_prompt(
            custom,
            &[
                ("schema", schema),
                ("analysis", analysis),
                ("sourcePath", source_path),
                ("source", source),
            ],
            &["schema", "analysis", "sourcePath", "source"],
        )
    };
    format!("{body}\n\n{LOCKED_GENERATION_RULES}")
}

fn build_repair_prompt(source_path: &str, draft: &str) -> String {
    let draft = draft.replace("\r\n", "\n");
    let draft = draft.trim();
    let draft: String = draft.chars().take(8000).collect();
    format!(
        "The previous reply had no wiki FILE block. Reply again with only FILE blocks.\nDo not explain. Do not create or edit files.\n---FILE: wiki/concepts/example.md---\npage body\n---END FILE---\nPaths stay under wiki/ and end in .md.\n\nSource path: {source_path}\n\nPrevious reply:\n{}",
        if draft.is_empty() { "(empty)" } else { draft.as_str() }
    )
}

fn fill_prompt(template: &str, vars: &[(&str, &str)], required: &[&str]) -> String {
    let mut text = template.to_string();
    let mut missing = Vec::new();
    for (key, value) in vars {
        let token = format!("{{{{{key}}}}}");
        if text.contains(&token) {
            text = text.replace(&token, value);
        } else if required.contains(key) {
            missing.push((*key, *value));
        }
    }
    if !missing.is_empty() {
        text.push_str("\n\n");
        for (index, (key, value)) in missing.iter().enumerate() {
            if index > 0 {
                text.push_str("\n\n");
            }
            text.push_str(key);
            text.push_str(":\n");
            text.push_str(value);
        }
    }
    text
}

fn parse_file_blocks(text: &str) -> Vec<Page> {
    let normalized = strip_code_fences(&text.replace("\r\n", "\n"));
    let mut marks: Vec<(String, usize, usize)> = Vec::new();
    let mut cursor = 0;
    while cursor < normalized.len() {
        let Some(found) = normalized[cursor..].find("---") else {
            break;
        };
        let at = cursor + found;
        if let Some((path, header_len)) = match_file_header(&normalized[at..]) {
            marks.push((path, at, at + header_len));
            cursor = at + header_len;
        } else {
            cursor = at + 3;
        }
    }
    marks
        .iter()
        .enumerate()
        .map(|(index, (path, _header, body_at))| {
            let end = marks
                .get(index + 1)
                .map(|next| next.1)
                .unwrap_or(normalized.len());
            let mut content = normalized[*body_at..end].to_string();
            if let Some(closed) = find_end_file(&content) {
                content = content[..closed].to_string();
            }
            Page {
                path: path.clone(),
                content,
            }
        })
        .collect()
}

fn match_file_header(text: &str) -> Option<(String, usize)> {
    if !text.starts_with("---") {
        return None;
    }
    let mut index = skip_ws(text, 3);
    let rest = text.get(index..)?;
    if !starts_with_ascii_ignore_case(rest, "FILE:") {
        return None;
    }
    index += 5;
    index = skip_ws(text, index);
    let line_end = text.get(index..)?.find('\n')?;
    let line = text.get(index..index + line_end)?.trim();
    let dash = line.rfind("---")?;
    let path = line[..dash]
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'' || ch == '`')
        .replace('\\', "/");
    if path.is_empty() {
        return None;
    }
    Some((path, index + line_end + 1))
}

fn find_end_file(content: &str) -> Option<usize> {
    let mut cursor = 0;
    while cursor < content.len() {
        let Some(found) = content[cursor..].find("---") else {
            return None;
        };
        let at = cursor + found;
        let mut index = skip_ws(content, at + 3);
        let rest = content.get(index..)?;
        if starts_with_ascii_ignore_case(rest, "END FILE") {
            index += 8;
            index = skip_ws(content, index);
            if content.get(index..)?.starts_with("---") {
                return Some(at);
            }
        }
        cursor = at + 3;
    }
    None
}

/// `text[..n]` panics when `n` lands inside a multibyte character.
/// A markdown rule followed by CJK, such as `---\n\n# 决策`, is not a FILE header.
fn starts_with_ascii_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn skip_ws(text: &str, mut index: usize) -> usize {
    while text.get(index..).is_some_and(|rest| {
        rest.starts_with(' ') || rest.starts_with('\t') || rest.starts_with('\r')
    }) {
        index += 1;
    }
    index
}

fn strip_code_fences(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("```") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(lang_end) = after.find('\n') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let lang = &after[..lang_end];
        if !lang
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            out.push_str("```");
            rest = &rest[start + 3..];
            continue;
        }
        let body = &after[lang_end + 1..];
        if let Some(end) = body.find("```") {
            out.push_str(&body[..end]);
            rest = &body[end + 3..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn page_path_ok(raw: &str) -> bool {
    let text = raw.trim().replace('\\', "/");
    if !text.starts_with("wiki/") || !text.ends_with(".md") {
        return false;
    }
    text.split('/').all(|segment| {
        !segment.is_empty() && segment != "." && segment != ".." && !segment.starts_with('.')
    })
}

fn is_aggregate_wiki_path(path: &str) -> bool {
    matches!(
        path.trim().replace('\\', "/").to_ascii_lowercase().as_str(),
        "wiki/index.md" | "wiki/overview.md" | "wiki/log.md"
    )
}

fn source_stem(source_path: &str) -> String {
    let base = source_path.trim().replace('\\', "/");
    let base = base.rsplit('/').next().unwrap_or("source");
    let stem = base.rsplit_once('.').map(|(name, _)| name).unwrap_or(base);
    let mut safe = String::new();
    let mut prev_dash = false;
    for ch in stem.chars() {
        let keep = ch.is_alphanumeric() || ch == '.' || ch == '_' || ch == '-';
        if keep {
            if safe.chars().count() < 60 {
                safe.push(ch);
            }
            prev_dash = false;
        } else if !prev_dash && safe.chars().count() < 60 {
            safe.push('-');
            prev_dash = true;
        }
    }
    let safe = safe.trim_matches('-').to_string();
    if safe.is_empty() {
        "source".into()
    } else {
        safe
    }
}

fn fallback_wiki_page(source_path: &str, body: &str) -> Option<Page> {
    let text = body.replace("\r\n", "\n");
    let text = text.trim();
    if text.chars().count() < 40 {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("max turns reached")
        || lower.contains("wiki_no_pages")
        || lower.contains("wiki_complete")
        || lower.contains("unknown model id")
        || text.contains("Couldn't set model")
    {
        return None;
    }
    let path = format!("wiki/sources/{}.md", source_stem(source_path));
    if !page_path_ok(&path) {
        return None;
    }
    let content = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    Some(Page { path, content })
}

fn write_aggregates(project: &Path, source_path: &str, pages: &[Page]) -> Result<(), String> {
    if pages.is_empty() {
        return Ok(());
    }
    let index = read_optional(project, "wiki/index.md")?;
    let overview = read_optional(project, "wiki/overview.md")?;
    let log = read_optional(project, "wiki/log.md")?;
    let lines = recent_page_lines(&index, pages);
    let date = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mut next = vec![WikiPageInput {
        path: "wiki/log.md".into(),
        content: build_ingest_log(&log, source_path, &date),
    }];
    if !lines.is_empty() {
        next.insert(
            0,
            WikiPageInput {
                path: "wiki/overview.md".into(),
                content: update_recent_overview(&overview, &lines),
            },
        );
        next.insert(
            0,
            WikiPageInput {
                path: "wiki/index.md".into(),
                content: update_recent_index(&index, &lines),
            },
        );
    }
    gate::write_pages(project, &next, true)?;
    Ok(())
}

fn build_ingest_log(existing: &str, source_path: &str, date: &str) -> String {
    let entry = format!("## [{date}] ingest | {source_path}");
    if existing.trim().is_empty() {
        format!("# Wiki Log\n\n{entry}\n")
    } else {
        format!("{}\n\n{entry}\n", existing.trim_end())
    }
}

fn update_recent_index(index: &str, additions: &[String]) -> String {
    let lines: Vec<&str> = index.trim_end().split('\n').collect();
    let start = lines.iter().position(|line| line.trim() == RECENT_HEADING);
    let prefix: Vec<&str> = if let Some(start) = start {
        lines[..start].to_vec()
    } else {
        lines.clone()
    };
    let section_end = start.and_then(|start| {
        lines
            .iter()
            .enumerate()
            .find(|(position, line)| *position > start && line.starts_with("## "))
            .map(|(position, _)| position)
    });
    let existing: Vec<String> = if let Some(start) = start {
        let end = section_end.unwrap_or(lines.len());
        lines[start + 1..end]
            .iter()
            .filter(|line| line.starts_with("- "))
            .map(|line| (*line).to_string())
            .collect()
    } else {
        Vec::new()
    };
    let suffix: Vec<&str> = section_end
        .map(|end| lines[end..].to_vec())
        .unwrap_or_default();
    let mut recent = Vec::new();
    for line in additions.iter().chain(existing.iter()) {
        if !recent.iter().any(|item: &String| item == line) {
            recent.push(line.clone());
        }
        if recent.len() == 200 {
            break;
        }
    }
    let mut out = prefix.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out.push('\n');
    out.push_str(RECENT_HEADING);
    out.push('\n');
    for line in recent {
        out.push_str(&line);
        out.push('\n');
    }
    if !suffix.is_empty() {
        out.push('\n');
        out.push_str(&suffix.join("\n"));
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn update_recent_overview(overview: &str, additions: &[String]) -> String {
    let base = if overview.trim().is_empty() {
        "---\ntype: overview\ntitle: Project Overview\ntags: []\nrelated: []\n---\n\n# Overview\n"
            .to_string()
    } else {
        overview.to_string()
    };
    let existing = if let (Some(start), Some(end)) = (
        base.find(OVERVIEW_RECENT_START),
        base.find(OVERVIEW_RECENT_END),
    ) {
        if end > start {
            base[start + OVERVIEW_RECENT_START.len()..end]
                .split('\n')
                .filter(|line| line.starts_with("- "))
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let mut recent = Vec::new();
    for line in additions.iter().chain(existing.iter()) {
        if !recent.iter().any(|item: &String| item == line) {
            recent.push(line.clone());
        }
        if recent.len() == 50 {
            break;
        }
    }
    let mut block = String::new();
    block.push_str(OVERVIEW_RECENT_START);
    block.push('\n');
    block.push_str(RECENT_HEADING);
    block.push('\n');
    for line in recent {
        block.push_str(&line);
        block.push('\n');
    }
    block.push_str(OVERVIEW_RECENT_END);
    if let (Some(start), Some(end)) = (
        base.find(OVERVIEW_RECENT_START),
        base.find(OVERVIEW_RECENT_END),
    ) {
        if end > start {
            return format!(
                "{}{}{}",
                &base[..start],
                block,
                &base[end + OVERVIEW_RECENT_END.len()..]
            );
        }
    }
    format!("{}\n\n{block}\n", base.trim_end())
}

fn recent_page_lines(index: &str, pages: &[Page]) -> Vec<String> {
    let mut known = linked_targets(index);
    let mut lines = Vec::new();
    for page in pages {
        let path = page.path.trim().replace('\\', "/");
        if !path.starts_with("wiki/") || !path.ends_with(".md") || is_aggregate_wiki_path(&path) {
            continue;
        }
        let target = path
            .trim_start_matches("wiki/")
            .trim_end_matches(".md")
            .to_string();
        let key = target.to_ascii_lowercase();
        if target.is_empty() || known.contains(&key) {
            continue;
        }
        known.push(key);
        lines.push(format!(
            "- [[{target}]] — {}",
            page_title(&path, &page.content)
        ));
    }
    lines
}

fn linked_targets(index: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = index;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let inner = &after[..end];
        let target = inner.split(['#', '|']).next().unwrap_or("").trim();
        if !target.is_empty() {
            let key = target
                .trim_start_matches("wiki/")
                .trim_end_matches(".md")
                .to_ascii_lowercase();
            if !found.contains(&key) {
                found.push(key);
            }
        }
        rest = &after[end + 2..];
    }
    found
}

fn page_title(path: &str, content: &str) -> String {
    if let Some(body) = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
    {
        if let Some(end) = body.find("\n---") {
            let front = &body[..end];
            if let Some(line) = front.split('\n').find(|row| {
                row.trim_start().to_ascii_lowercase().starts_with("title")
                    && row
                        .split(':')
                        .next()
                        .is_some_and(|name| name.trim().eq_ignore_ascii_case("title"))
            }) {
                let mut value = line
                    .split_once(':')
                    .map(|(_, value)| value.trim())
                    .unwrap_or("");
                if (value.starts_with('"') && value.ends_with('"') && value.len() >= 2)
                    || (value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2)
                {
                    value = &value[1..value.len() - 1];
                }
                if !value.trim().is_empty() {
                    return value.trim().to_string();
                }
            }
        }
    }
    for line in content.split('\n') {
        if let Some(title) = line.strip_prefix("# ") {
            if !title.trim().is_empty() {
                return title.trim().to_string();
            }
        }
    }
    path.rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".md")
        .to_string()
}

fn add_usage(left: Option<WikiUsage>, right: Option<WikiUsage>) -> Option<WikiUsage> {
    match (left, right) {
        (None, None) => None,
        (Some(usage), None) | (None, Some(usage)) => Some(usage),
        (Some(left), Some(right)) => Some(WikiUsage {
            input_tokens: left.input_tokens + right.input_tokens,
            output_tokens: left.output_tokens + right.output_tokens,
            total_tokens: left.total_tokens + right.total_tokens,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-wiki-ingest-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn reply(text: &str) -> Result<ModelReply, String> {
        Ok(ModelReply {
            text: text.into(),
            usage: None,
            model_id: String::new(),
        })
    }

    #[test]
    fn unchanged_fingerprint_skips_the_model() {
        let dir = scratch();
        fs::create_dir_all(dir.join("raw/sources")).unwrap();
        fs::write(dir.join("raw/sources/note.md"), "A pump moves water.").unwrap();
        let prompts = WikiPrompts::default();
        let fingerprint = gate::fingerprint(&dir, "raw/sources/note.md").unwrap();
        gate::cache_put(
            &dir,
            "raw/sources/note.md",
            &cache_token(&fingerprint, &prompt_revision(&prompts)),
        )
        .unwrap();
        let result = run_ingest(
            &dir,
            "raw/sources/note.md",
            false,
            &prompts,
            |_prompt| Err("called".into()),
            |_| {},
        )
        .unwrap();
        assert!(result.skipped);
        assert!(result.written.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn changed_prompt_compiles_and_overwrites() {
        let dir = scratch();
        fs::create_dir_all(dir.join("raw/sources")).unwrap();
        fs::write(dir.join("raw/sources/note.md"), "A pump moves water.").unwrap();
        let old = WikiPrompts {
            analyze: "old".into(),
            ..WikiPrompts::default()
        };
        let fingerprint = gate::fingerprint(&dir, "raw/sources/note.md").unwrap();
        gate::cache_put(
            &dir,
            "raw/sources/note.md",
            &cache_token(&fingerprint, &prompt_revision(&old)),
        )
        .unwrap();
        let prompts = WikiPrompts {
            analyze: "new".into(),
            ..WikiPrompts::default()
        };
        let result = run_ingest(
            &dir,
            "raw/sources/note.md",
            false,
            &prompts,
            |prompt| {
                if prompt.contains("Purpose:") {
                    reply("entities")
                } else {
                    reply("---FILE: wiki/concepts/pump.md---\n# Pump\n---END FILE---")
                }
            },
            |_| {},
        )
        .unwrap();
        assert!(!result.skipped);
        assert_eq!(result.written, vec!["wiki/concepts/pump.md".to_string()]);
        assert!(dir.join("wiki/concepts/pump.md").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_blocks_split_on_the_next_header() {
        let pages = parse_file_blocks(
            "---FILE: wiki/index.md---\n# Index\n---FILE: wiki/concepts/a.md---\n# A\n---END FILE---",
        );
        assert_eq!(pages[0].path, "wiki/index.md");
        assert_eq!(pages[0].content, "# Index\n");
        assert_eq!(pages[1].path, "wiki/concepts/a.md");
        assert_eq!(pages[1].content, "# A\n");
        let fenced =
            parse_file_blocks("```md\n--- FILE: wiki/a.md ---\r\nbody\r\n--- END FILE ---\n```");
        assert_eq!(fenced.len(), 1);
        assert_eq!(fenced[0].path, "wiki/a.md");
        assert_eq!(fenced[0].content, "body\n");
        let cjk = parse_file_blocks(
            "---\n\n# 决策：按天趋势\n\n---FILE: wiki/concepts/decision.md---\n# 决策\n\n---\n\n更多说明\n---END FILE---",
        );
        assert_eq!(cjk.len(), 1);
        assert_eq!(cjk[0].path, "wiki/concepts/decision.md");
        assert!(cjk[0].content.contains("决策"));
        assert!(cjk[0].content.contains("更多说明"));
    }

    #[test]
    fn one_library_lock_rejects_a_second_acquire() {
        let first = try_acquire("E:/library-lock").unwrap();
        assert!(is_busy("E:/library-lock"));
        assert_eq!(
            try_acquire("E:/library-lock").unwrap_err(),
            "wiki_ingest_busy"
        );
        drop(first);
        assert!(!is_busy("E:/library-lock"));
    }
}
