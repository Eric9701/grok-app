//! Structural lint: broken wikilinks and pages nothing points at.
//! `index.md` and `log.md` are aggregate files, not orphan candidates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;

use super::frontmatter::{self, is_stale_status};
use super::path::require_project;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiBroken {
    pub path: String,
    pub target: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiDuplicate {
    pub title: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiLint {
    pub broken: Vec<WikiBroken>,
    pub orphans: Vec<String>,
    pub duplicates: Vec<WikiDuplicate>,
    pub stale: Vec<String>,
    pub missing_projects: Vec<String>,
}

const RAW_FILE_CAP: usize = 200;

/// Files under `{project}/raw`, as `raw/...` paths. Hidden names and symlinks are skipped.
pub fn list_raw(project: &Path) -> Result<Vec<String>, String> {
    let root = require_project(project)?;
    let raw = root.join("raw");
    let mut files = Vec::new();
    if raw.is_dir() {
        collect_files(&raw, &raw, &mut files)?;
    }
    files.sort();
    files.truncate(RAW_FILE_CAP);
    Ok(files)
}

/// Directories under `raw/` and `wiki/`, including those two roots.
/// Hidden names and symlinks are skipped, so empty template folders still show.
pub fn list_dirs(project: &Path) -> Result<Vec<String>, String> {
    let root = require_project(project)?;
    let mut dirs = Vec::new();
    for top in ["raw", "wiki"] {
        let base = root.join(top);
        if base.is_dir() && !is_link(&base) {
            dirs.push(top.to_string());
            collect_dirs(&base, top, &mut dirs)?;
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata()
        .map(|meta| meta.file_type().is_symlink())
        .unwrap_or(false)
}

fn collect_dirs(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("wiki_io:{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("wiki_io:{e}"))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name.contains('/') || name.contains('\\') {
            continue;
        }
        let path = entry.path();
        if is_link(&path) || !path.is_dir() {
            continue;
        }
        let rel = format!("{prefix}/{name}");
        if super::sessions::is_hidden_session_dir(&rel) {
            continue;
        }
        out.push(rel.clone());
        collect_dirs(&path, &rel, out)?;
    }
    Ok(())
}

pub fn list_pages(project: &Path) -> Result<Vec<String>, String> {
    let root = require_project(project)?;
    let pages = relative_pages(&root.join("wiki"))?;
    Ok(pages.into_iter().map(|rel| format!("wiki/{rel}")).collect())
}

fn relative_pages(wiki: &Path) -> Result<Vec<String>, String> {
    let mut pages = Vec::new();
    if wiki.is_dir() && !is_link(wiki) {
        visit_pages(wiki, wiki, &mut |rel, _| {
            pages.push(rel);
            Ok(())
        })?;
        pages.sort();
    }
    Ok(pages)
}

pub fn lint(project: &Path) -> Result<WikiLint, String> {
    let root = require_project(project)?;
    let wiki = root.join("wiki");
    let pages = relative_pages(&wiki)?;
    let by_rel: BTreeMap<String, ()> = pages.iter().map(|p| (p.clone(), ())).collect();
    let mut inbound: BTreeSet<String> = BTreeSet::new();
    let mut broken = Vec::new();
    for rel in &pages {
        let text = fs::read_to_string(wiki.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)))
            .unwrap_or_default();
        for target in wikilinks(&text) {
            match resolve(&target, &by_rel) {
                Some(hit) => {
                    inbound.insert(hit);
                }
                None => broken.push(WikiBroken {
                    path: format!("wiki/{rel}"),
                    target,
                }),
            }
        }
    }
    let orphans = pages
        .iter()
        .filter(|rel| !is_aggregate(rel) && !inbound.contains(*rel))
        .map(|rel| format!("wiki/{rel}"))
        .collect();
    let (duplicates, stale, missing_projects) = quality(&wiki, &pages);
    Ok(WikiLint {
        broken,
        orphans,
        duplicates,
        stale,
        missing_projects,
    })
}

const PROJECT_FOLDERS: &[&str] = &["decisions", "pitfalls", "snippets", "runbooks", "projects"];

fn quality(wiki: &Path, pages: &[String]) -> (Vec<WikiDuplicate>, Vec<String>, Vec<String>) {
    let today = chrono::Local::now().date_naive();
    let mut groups: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut titles: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut stale = Vec::new();
    let mut missing_projects = Vec::new();
    for rel in pages {
        if is_aggregate(rel) {
            continue;
        }
        let full = format!("wiki/{rel}");
        let text = fs::read_to_string(wiki.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)))
            .unwrap_or_default();
        let front = frontmatter::parse(&text);
        let title = frontmatter::title_of(&text, rel);
        let folder = rel.split('/').next().unwrap_or("").to_string();
        let key = (folder.clone(), normalize_title(&title));
        titles.entry(key.clone()).or_insert_with(|| title);
        groups.entry(key).or_default().push(full.clone());
        if is_stale_status(&front.status) || updated_is_old(&front.updated, today) {
            stale.push(full.clone());
        }
        if PROJECT_FOLDERS.contains(&folder.as_str()) && front.projects.is_empty() {
            missing_projects.push(full);
        }
    }
    let duplicates = groups
        .into_iter()
        .filter(|(_, paths)| paths.len() > 1)
        .map(|(key, paths)| WikiDuplicate {
            title: titles.get(&key).cloned().unwrap_or_default(),
            paths,
        })
        .collect();
    (duplicates, stale, missing_projects)
}

fn normalize_title(title: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in title.trim().chars() {
        if ch.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
                space = true;
            }
        } else {
            space = false;
            out.extend(ch.to_lowercase());
        }
    }
    out
}

fn updated_is_old(updated: &str, today: chrono::NaiveDate) -> bool {
    let Ok(date) = chrono::NaiveDate::parse_from_str(updated.trim(), "%Y-%m-%d") else {
        return false;
    };
    today.signed_duration_since(date).num_days() > 90
}

fn is_aggregate(rel: &str) -> bool {
    rel == "index.md" || rel == "log.md"
}

fn collect_files(dir: &Path, root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    if out.len() >= RAW_FILE_CAP {
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|e| format!("wiki_io:{e}"))?;
    for entry in entries {
        if out.len() >= RAW_FILE_CAP {
            break;
        }
        let entry = entry.map_err(|e| format!("wiki_io:{e}"))?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        if path
            .symlink_metadata()
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false)
        {
            continue;
        }
        if path.is_dir() {
            let rel = path
                .strip_prefix(root)
                .map(|item| item.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if super::sessions::is_hidden_session_file(&rel) {
                continue;
            }
            collect_files(&path, root, out)?;
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|_| "wiki_path".to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        if super::sessions::is_hidden_session_file(&rel) {
            continue;
        }
        if rel
            .split('/')
            .any(|segment| segment.is_empty() || segment.starts_with('.'))
        {
            continue;
        }
        out.push(format!("raw/{rel}"));
    }
    Ok(())
}

pub(super) fn visit_pages(
    dir: &Path,
    wiki: &Path,
    visit: &mut impl FnMut(String, &fs::DirEntry) -> Result<(), String>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("wiki_io:{e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("wiki_io:{e}"))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| format!("wiki_io:{e}"))?;
        if kind.is_symlink() || entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            visit_pages(&path, wiki, visit)?;
            continue;
        }
        if !kind.is_file() || path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let rel = path
            .strip_prefix(wiki)
            .map_err(|_| "wiki_path".to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        visit(rel, &entry)?;
    }
    Ok(())
}

pub(super) fn wikilinks(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            if let Some(end) = text[i + 2..].find("]]") {
                let raw = &text[i + 2..i + 2 + end];
                let target = raw.split(['|', '#']).next().unwrap_or("").trim();
                if !target.is_empty() {
                    out.push(target.replace('\\', "/"));
                }
                i += 2 + end + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn resolve(target: &str, pages: &BTreeMap<String, ()>) -> Option<String> {
    let mut t = target.trim().trim_start_matches("./").to_string();
    if t.starts_with("wiki/") {
        t = t.trim_start_matches("wiki/").to_string();
    }
    if !t.ends_with(".md") {
        t.push_str(".md");
    }
    if pages.contains_key(&t) {
        return Some(t);
    }
    if !t.contains('/') {
        let stem = t.trim_end_matches(".md");
        return pages
            .keys()
            .find(|rel| rel.rsplit('/').next().unwrap_or("").trim_end_matches(".md") == stem)
            .cloned();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_flags_duplicates_stale_pages_and_missing_projects() {
        let dir = std::env::temp_dir().join(format!("atlas-wiki-lint-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("wiki/pitfalls")).unwrap();
        let old = chrono::Local::now().date_naive() - chrono::Duration::days(120);
        fs::write(
            dir.join("wiki/pitfalls/a.md"),
            format!("---\ntitle: Pump\nupdated: {old}\nprojects: []\n---\n# Pump\n"),
        )
        .unwrap();
        fs::write(
            dir.join("wiki/pitfalls/b.md"),
            "---\ntitle: Pump\nstatus: active\nprojects:\n  - demo\n---\n# Pump\n",
        )
        .unwrap();
        let report = lint(&dir).unwrap();
        assert!(report.duplicates.iter().any(|item| item.paths.len() == 2));
        assert!(report.stale.iter().any(|path| path.ends_with("a.md")));
        assert!(report
            .missing_projects
            .iter()
            .any(|path| path.ends_with("a.md")));
        assert!(!report
            .missing_projects
            .iter()
            .any(|path| path.ends_with("b.md")));
        let _ = fs::remove_dir_all(&dir);
    }
}
