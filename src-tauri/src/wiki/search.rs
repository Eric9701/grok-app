//! Keyword search over `wiki/*.md`. No vector index.

use std::fs;
use std::path::Path;

use serde::Serialize;

use super::frontmatter::{self, is_stale_status};
use super::path::{read_text, require_project};
use super::project_key;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiHit {
    pub path: String,
    pub title: String,
    pub score: i32,
    pub snippet: String,
    #[serde(default)]
    pub page_type: String,
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub project_matched: bool,
}

pub struct WikiQuery<'a> {
    pub text: &'a str,
    pub limit: usize,
    pub cwd: Option<&'a str>,
    pub page_type: Option<&'a str>,
    pub include_stale: bool,
}

pub fn search(project: &Path, query: WikiQuery<'_>) -> Result<Vec<WikiHit>, String> {
    let root = require_project(project)?;
    let tokens = tokenize(query.text);
    if tokens.is_empty() {
        return Err("wiki_empty_query".into());
    }
    let identity = query
        .cwd
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .map(project_key::identity_for);
    let want_type = query
        .page_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());
    let mut hits = Vec::new();
    let mut pages: Vec<String> = Vec::new();
    collect_pages(&root.join("wiki"), &root.join("wiki"), &mut pages)?;
    for rel in pages {
        let full = format!("wiki/{rel}");
        let content = read_text(&root, &full).unwrap_or_default();
        let front = frontmatter::parse(&content);
        let title = frontmatter::title_of(&content, &rel);
        if !type_matches(want_type.as_deref(), &front.page_type, &rel) {
            continue;
        }
        let stale = is_stale_status(&front.status);
        if stale && !query.include_stale {
            continue;
        }
        let mut score = 0;
        let mut first: Option<usize> = None;
        let lower = content.to_lowercase();
        let title_l = title.to_lowercase();
        for token in &tokens {
            if title_l.contains(token) {
                score += 10;
            }
            if let Some(at) = lower.find(token) {
                score += 1;
                if first.is_none() {
                    first = Some(at);
                }
            }
        }
        if score == 0 {
            continue;
        }
        let project_matched = identity
            .as_ref()
            .is_some_and(|identity| project_key::matches(&front.projects, identity));
        if project_matched {
            score += 20;
        }
        if stale {
            score -= 8;
        }
        hits.push(WikiHit {
            path: full,
            title,
            score,
            snippet: snippet(&content, first.unwrap_or(0)),
            page_type: if front.page_type.is_empty() {
                rel.split('/').next().unwrap_or("").to_string()
            } else {
                front.page_type.clone()
            },
            projects: front.projects.clone(),
            updated: front.updated.clone(),
            status: if front.status.is_empty() {
                "active".into()
            } else {
                front.status.clone()
            },
            project_matched,
        });
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then(a.path.cmp(&b.path)));
    hits.truncate(query.limit.clamp(1, 50));
    Ok(hits)
}

fn type_matches(want: Option<&str>, page_type: &str, rel: &str) -> bool {
    let Some(want) = want else {
        return true;
    };
    let want = stem(want);
    let typed = stem(page_type);
    let folder = rel.split('/').next().unwrap_or("");
    want == typed || want == stem(folder)
}

fn stem(value: &str) -> String {
    value.trim().trim_end_matches('s').to_ascii_lowercase()
}

fn collect_pages(dir: &Path, wiki: &Path, out: &mut Vec<String>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|e| format!("wiki_io:{e}"))? {
        let path = entry.map_err(|e| format!("wiki_io:{e}"))?.path();
        if path
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            continue;
        }
        if path.is_dir() {
            collect_pages(&path, wiki, out)?;
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let rel = path
            .strip_prefix(wiki)
            .map_err(|_| "wiki_path".to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if rel.split('/').any(|s| s.starts_with('.')) {
            continue;
        }
        out.push(rel);
    }
    Ok(())
}

fn snippet(content: &str, at: usize) -> String {
    let start = at.saturating_sub(40);
    let end = (at + 120).min(content.len());
    let mut start = floor_char(content, start);
    let end = floor_char(content, end);
    if start > end {
        start = 0;
    }
    content[start..end].replace('\n', " ")
}

fn floor_char(text: &str, mut i: usize) -> usize {
    if i >= text.len() {
        return text.len();
    }
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn tokenize(query: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk = String::new();
    let flush_word = |word: &mut String, out: &mut Vec<String>| {
        if word.chars().count() >= 2 {
            out.push(word.to_lowercase());
        }
        word.clear();
    };
    let flush_cjk = |cjk: &mut String, out: &mut Vec<String>| {
        let chars: Vec<char> = cjk.chars().collect();
        if chars.len() == 1 {
            out.push(chars[0].to_string());
        } else {
            for pair in chars.windows(2) {
                out.push(pair.iter().collect());
            }
        }
        cjk.clear();
    };
    for ch in query.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk, &mut out);
            word.push(ch);
        } else if is_cjk(ch) {
            flush_word(&mut word, &mut out);
            cjk.push(ch);
        } else {
            flush_word(&mut word, &mut out);
            flush_cjk(&mut cjk, &mut out);
        }
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-wiki-search-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("wiki/pitfalls")).unwrap();
        dir
    }

    fn query<'a>(text: &'a str, cwd: Option<&'a str>, include_stale: bool) -> WikiQuery<'a> {
        WikiQuery {
            text,
            limit: 8,
            cwd,
            page_type: None,
            include_stale,
        }
    }

    #[test]
    fn project_match_outranks_a_generic_hit_and_stale_hides() {
        let dir = scratch();
        fs::write(
            dir.join("wiki/pitfalls/here.md"),
            "---\ntitle: Pump\ntype: pitfall\nprojects:\n  - e:/notes/demo\nstatus: active\n---\n\n# Pump\n\nwater\n",
        )
        .unwrap();
        fs::write(
            dir.join("wiki/pitfalls/other.md"),
            "---\ntitle: Pump\ntype: pitfall\nprojects:\n  - other\nstatus: active\n---\n\n# Pump\n\nwater\n",
        )
        .unwrap();
        fs::write(
            dir.join("wiki/pitfalls/old.md"),
            "---\ntitle: Pump\ntype: pitfall\nstatus: stale\n---\n\n# Pump\n\nwater\n",
        )
        .unwrap();
        let hits = search(&dir, query("pump", Some(r"E:\Notes\Demo"), false)).unwrap();
        assert_eq!(hits[0].path, "wiki/pitfalls/here.md");
        assert!(hits[0].project_matched);
        assert!(hits.iter().all(|hit| hit.path != "wiki/pitfalls/old.md"));
        let with_stale = search(&dir, query("pump", None, true)).unwrap();
        assert!(with_stale.iter().any(|hit| hit.status == "stale"));
        let _ = fs::remove_dir_all(&dir);
    }
}
