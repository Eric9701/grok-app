//! Indexed search with a file-scan fallback for unavailable caches.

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
    super::index::search(project, &query).or_else(|_| scan(project, query))
}

fn scan(project: &Path, query: WikiQuery<'_>) -> Result<Vec<WikiHit>, String> {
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

pub(super) fn type_matches(want: Option<&str>, page_type: &str, rel: &str) -> bool {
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

pub(super) fn snippet(content: &str, at: usize) -> String {
    let start = at.saturating_sub(40);
    let end = (at + 120).min(content.len());
    let mut start = floor_char(content, start);
    let end = floor_char(content, end);
    if start > end {
        start = 0;
    }
    content[start..end].replace('\n', " ")
}

pub(super) fn floor_char(text: &str, mut i: usize) -> usize {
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

pub(super) fn is_cjk(ch: char) -> bool {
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
    fn index_pages_cross_batch_links_deep_text_and_updates() {
        use super::super::{gate, index};
        let dir = scratch();
        for i in 0..401 {
            fs::write(
                dir.join(format!("wiki/pitfalls/{i:03}.md")),
                format!("# Page {i}\n[[000]]"),
            )
            .unwrap();
        }
        let path = "wiki/pitfalls/400.md";
        let update = |content: String| {
            gate::write_pages(
                &dir,
                &[gate::WikiPageInput {
                    path: path.into(),
                    content,
                }],
                true,
            )
            .unwrap();
        };
        update(format!(
            "---\ntitle: 设备\ntype: concept\nrelated: [001]\n---\n{}\n## 维护\n专用水泵 [[000]]",
            "资料".repeat(3000)
        ));
        let (pages, count) = index::list(&dir, 400, 400).unwrap();
        assert_eq!(count, 401);
        assert_eq!(pages[0].path, path);
        let graph = index::graph(&dir).unwrap();
        assert_eq!(graph.len(), 401);
        assert_eq!(graph[400]["links"], serde_json::json!(["000", "001"]));
        assert_eq!(index::graph_matches(&dir, "专用水泵").unwrap(), [path]);
        let result = index::search(&dir, &query("专用水泵", None, false)).unwrap();
        assert_eq!(result.len(), 1);
        assert!(result[0].snippet.contains("专用水泵"));
        update("# New name\ncompressor".into());
        assert!(index::search(&dir, &query("专用水泵", None, false))
            .unwrap()
            .is_empty());
        assert_eq!(
            index::search(&dir, &query("compressor", None, false))
                .unwrap()
                .len(),
            1
        );
        fs::rename(dir.join(path), dir.join("wiki/new.md")).unwrap();
        index::invalidate(&dir.canonicalize().unwrap());
        assert_eq!(
            index::search(&dir, &query("compressor", None, false)).unwrap()[0].path,
            "wiki/new.md"
        );
        gate::remove_page(&dir, "wiki/new.md").unwrap();
        assert!(index::search(&dir, &query("compressor", None, false))
            .unwrap()
            .is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn compare_top_ten_on_ambiguous_titles() {
        use super::super::index;
        let dir = scratch();
        let queries = [
            "认证失败",
            "模型路由",
            "任务编排",
            "增量索引",
            "服务发现",
            "缓存失效",
            "worker timeout",
            "session replay",
            "token refresh",
            "retry policy",
        ];
        for (i, term) in queries.iter().enumerate() {
            for j in 0..12 {
                fs::write(
                    dir.join(format!("wiki/pitfalls/{i}-{j}.md")),
                    format!("# {term} 案例 {j}\n其他内容"),
                )
                .unwrap();
            }
            fs::write(
                dir.join(format!("wiki/pitfalls/target{i}.md")),
                format!("# {term}\n定义"),
            )
            .unwrap();
        }
        let mut counts = [0, 0];
        for (i, term) in queries.iter().enumerate() {
            let q = || WikiQuery {
                limit: 10,
                ..query(term, None, false)
            };
            for (engine, hits) in [scan(&dir, q()).unwrap(), index::search(&dir, &q()).unwrap()]
                .into_iter()
                .enumerate()
            {
                if hits
                    .iter()
                    .any(|h| h.path == format!("wiki/pitfalls/target{i}.md"))
                {
                    counts[engine] += 1;
                }
            }
        }
        println!(
            "exact title recall@10 (of {}): scan={} indexed={}",
            queries.len(),
            counts[0],
            counts[1]
        );
        assert_eq!(counts[1], queries.len());
        assert!(counts[1] > counts[0]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "synthetic disk benchmark, run with --ignored --nocapture"]
    fn wiki_retrieval_baseline() {
        use super::super::index;
        use std::time::Instant;
        let dir = scratch();
        let size: usize = std::env::var("WIKI_BENCH_SIZE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1000)
            .max(20);
        for i in 0..size {
            fs::write(
                dir.join(format!("wiki/pitfalls/{i:05}.md")),
                format!(
                    "# Token {i} context\n## Deployment\n[[00000]]\n{}\nError code ATLAS{i}",
                    "部署与调试，运维文档\n".repeat(20)
                ),
            )
            .unwrap();
        }
        let start = Instant::now();
        let pages = index::graph(&dir).unwrap();
        assert_eq!(pages.len(), size);
        println!("pages {size} build+graph {:?}", start.elapsed());
        for indexed in [false, true] {
            if !indexed && std::env::var_os("WIKI_BENCH_INDEX_ONLY").is_some() {
                continue;
            }
            if indexed {
                index::invalidate(&dir.canonicalize().unwrap());
                let start = Instant::now();
                index::search(&dir, &query("ATLAS9999", None, false)).unwrap();
                println!("index refresh + query {:?}", start.elapsed());
            }
            let mut times = vec![];
            let mut correct = 0;
            for i in 0..20 {
                let target = size - 1 - i;
                let term = format!("ATLAS{target}");
                let q = query(&term, None, false);
                let start = Instant::now();
                let hits = if indexed {
                    index::search(&dir, &q)
                } else {
                    scan(&dir, q)
                }
                .unwrap();
                times.push(start.elapsed());
                if hits
                    .first()
                    .is_some_and(|h| h.path == format!("wiki/pitfalls/{target:05}.md"))
                {
                    correct += 1;
                }
            }
            times.sort();
            println!(
                "indexed={indexed} p50={:?} p95={:?} hit@1={correct}/20",
                times[9], times[18]
            );
        }
        fs::remove_dir_all(dir).unwrap();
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
