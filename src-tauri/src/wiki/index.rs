//! Rebuildable per-library index. Markdown is always the source of truth.
use super::{
    frontmatter, lint, path, project_key,
    search::{self, WikiHit, WikiQuery},
};
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;
#[derive(Default)]
struct Library {
    index: Mutex<Option<Index>>,
    dirty: AtomicBool,
}

static LIBRARIES: LazyLock<Mutex<HashMap<PathBuf, Arc<Library>>>> = LazyLock::new(Default::default);

struct Index {
    db: Connection,
    checked: Option<Instant>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphPage {
    path: String,
    title: String,
    page_type: String,
    sources: Vec<String>,
    links: Vec<String>,
    excerpt: String,
}

fn error(e: impl std::fmt::Display) -> String {
    format!("wiki_index:{e}")
}

#[cfg(not(test))]
fn open(root: &Path) -> Result<Connection> {
    use sha2::{Digest, Sha256};
    let dir = directories::ProjectDirs::from("com", "atlasapp", "atlas-app")
        .ok_or("wiki_index")?
        .cache_dir()
        .join("wiki-v1");
    std::fs::create_dir_all(&dir).map_err(error)?;
    let key = hex::encode(Sha256::digest(root.as_os_str().as_encoded_bytes()));
    Connection::open(dir.join(format!("{key}.sqlite"))).map_err(error)
}

#[cfg(test)]
fn open(_: &Path) -> Result<Connection> {
    // SQLite creates a private temporary database, removed when closed.
    Connection::open("").map_err(error)
}

impl Index {
    fn new(root: &Path) -> Result<Self> {
        Self::initialize(open(root)?)
    }

    fn initialize(db: Connection) -> Result<Self> {
        db.execute_batch(
            "
            PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS docs(
              id INTEGER PRIMARY KEY, path TEXT UNIQUE, stamp TEXT, meta TEXT, graph TEXT
            );
            CREATE TABLE IF NOT EXISTS chunks(
              id INTEGER PRIMARY KEY, doc INTEGER REFERENCES docs(id) ON DELETE CASCADE, body TEXT
            );
            CREATE INDEX IF NOT EXISTS chunks_doc ON chunks(doc);
            CREATE VIRTUAL TABLE IF NOT EXISTS terms USING fts5(title, heading, body);
            CREATE TRIGGER IF NOT EXISTS drop_terms AFTER DELETE ON chunks BEGIN
              DELETE FROM terms WHERE rowid=old.id;
            END;",
        )
        .map_err(error)?;
        Ok(Self { db, checked: None })
    }

    fn reconcile(&mut self, root: &Path) -> Result<()> {
        if self
            .checked
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return Ok(());
        }
        let tx = self.db.transaction().map_err(error)?;
        let mut old = tx
            .prepare("SELECT path,stamp FROM docs")
            .map_err(error)?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error)?
            .collect::<rusqlite::Result<HashMap<_, _>>>()
            .map_err(error)?;
        let wiki = root.join("wiki");
        if wiki.is_dir() {
            lint::visit_pages(&wiki, &wiki, &mut |rel, entry| {
                let rel = format!("wiki/{rel}");
                let file = entry.metadata().map_err(error)?;
                let stamp = format!(
                    "{}:{}",
                    file.len(),
                    file.modified()
                        .map_err(error)?
                        .duration_since(UNIX_EPOCH)
                        .map_err(error)?
                        .as_nanos()
                );
                if let Some(previous) = old.remove(&rel) {
                    if previous == stamp {
                        return Ok(());
                    }
                    tx.execute("DELETE FROM docs WHERE path=?1", [&rel])
                        .map_err(error)?;
                }
                let content = match path::read_text(root, &rel) {
                    Ok(content) => content,
                    Err(e) if e == "wiki_missing" => return Ok(()),
                    Err(e) => return Err(e),
                };
                insert(&tx, &rel, &stamp, &content)
            })?;
        }
        for rel in old.keys() {
            tx.execute("DELETE FROM docs WHERE path=?1", [rel])
                .map_err(error)?;
        }
        tx.commit().map_err(error)?;
        self.checked = Some(Instant::now());
        Ok(())
    }
}

pub(super) fn invalidate(root: &Path) {
    let entry = LIBRARIES.lock().get(root).cloned();
    if let Some(entry) = entry {
        // A write must not wait on a background initial build.
        entry.dirty.store(true, Ordering::Release);
    }
}

fn with_index<T>(project: &Path, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let root = path::require_project(project)?;
    path::resolve_inside(&root, "wiki")?;
    let entry = {
        let mut libraries = LIBRARIES.lock();
        if libraries.len() >= 8 && !libraries.contains_key(&root) {
            libraries.retain(|_, v| Arc::strong_count(v) > 1);
        }
        libraries.entry(root.clone()).or_default().clone()
    };
    let mut guard = entry.index.lock();
    if guard.is_none() {
        *guard = Some(Index::new(&root).or_else(|_| {
            // A damaged or read-only disk cache must not block library access.
            Index::initialize(Connection::open("").map_err(error)?)
        })?);
    }
    let index = guard.as_mut().unwrap();
    if entry.dirty.swap(false, Ordering::AcqRel) {
        index.checked = None;
    }
    index.reconcile(&root)?;
    action(&index.db)
}

fn insert(db: &Connection, rel: &str, stamp: &str, content: &str) -> Result<()> {
    let meta = frontmatter::meta_for(rel, content);
    let front = frontmatter::parse(content);
    let mut links = lint::wikilinks(content);
    for raw in front.related {
        let target = raw
            .trim_matches(['[', ']'])
            .split(['|', '#'])
            .next()
            .unwrap_or("")
            .trim();
        if !target.is_empty() {
            links.push(target.to_string());
        }
    }
    let body = frontmatter::without_header(content);
    let graph = GraphPage {
        path: rel.to_string(),
        title: meta.title.clone(),
        page_type: front.page_type,
        sources: front.sources,
        links,
        excerpt: body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("")
            .chars()
            .take(140)
            .collect(),
    };
    db.prepare_cached("INSERT INTO docs(path,stamp,meta,graph) VALUES(?,?,?,?)")
        .map_err(error)?
        .execute(params![
            rel,
            stamp,
            serde_json::to_string(&meta).map_err(error)?,
            serde_json::to_string(&graph).map_err(error)?
        ])
        .map_err(error)?;
    let doc = db.last_insert_rowid();
    let title = terms(&meta.title);
    let mut chunk_stmt = db
        .prepare_cached("INSERT INTO chunks(doc,body) VALUES(?,?)")
        .map_err(error)?;
    let mut fts = db
        .prepare_cached("INSERT INTO terms(rowid,title,heading,body) VALUES(?,?,?,?)")
        .map_err(error)?;
    for (heading, text) in chunks(body) {
        chunk_stmt.execute(params![doc, text]).map_err(error)?;
        fts.execute(params![
            db.last_insert_rowid(),
            title,
            terms(&heading),
            terms(text)
        ])
        .map_err(error)?;
    }
    Ok(())
}

// Prefer section and paragraph boundaries. Keep fenced code together. For long
// uninterrupted prose, split on a character boundary with a small overlap.
fn chunks(body: &str) -> Vec<(String, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut offset = 0;
    let mut heading = "";
    let mut fence = None;
    for line in body.split_inclusive('\n') {
        let s = line.trim();
        let marker = ["~~~", "```"].into_iter().find(|m| s.starts_with(m));
        let section = s.trim_start_matches('#');
        let heading_line = section.len() < s.len() && section.starts_with(' ');
        if fence.is_none() {
            if offset > start
                && (heading_line
                    || offset - start >= 2400
                    || (offset - start >= 1600 && (s.is_empty() || marker.is_some())))
            {
                out.push((heading.to_string(), &body[start..offset]));
                start = offset;
            }
            if heading_line {
                heading = section.trim();
            }
            if marker.is_none() {
                while offset + line.len() - start > 3200 {
                    let end = search::floor_char(body, start + 2800);
                    out.push((heading.to_string(), &body[start..end]));
                    start = search::floor_char(body, end - 280);
                }
            }
            fence = marker;
        } else if marker == fence {
            fence = None;
        }
        offset += line.len();
    }
    if start < body.len() || out.is_empty() {
        out.push((heading.to_string(), &body[start..]));
    }
    out
}

fn terms(text: &str) -> String {
    let mut tokens = search::tokenize(text);
    // A single-character query must also find the last character of a CJK run.
    tokens.extend(
        text.chars()
            .filter(|ch| search::is_cjk(*ch))
            .map(|ch| ch.to_string()),
    );
    tokens.join(" ")
}

pub(super) fn graph(project: &Path) -> Result<Vec<serde_json::Value>> {
    with_index(project, |db| {
        let mut stmt = db
            .prepare("SELECT graph FROM docs ORDER BY path")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?;
        rows.map(|row| serde_json::from_str(&row.map_err(error)?).map_err(error))
            .collect()
    })
}

pub(super) fn list(
    project: &Path,
    offset: usize,
    limit: usize,
) -> Result<(Vec<frontmatter::WikiPageMeta>, usize)> {
    with_index(project, |db| {
        let count = db
            .query_row("SELECT count(*) FROM docs", [], |r| r.get(0))
            .map_err(error)?;
        let mut stmt = db
            .prepare("SELECT meta FROM docs ORDER BY path LIMIT ? OFFSET ?")
            .map_err(error)?;
        let rows = stmt
            .query_map(params![limit, offset], |r| r.get::<_, String>(0))
            .map_err(error)?;
        let pages = rows
            .map(|row| serde_json::from_str(&row.map_err(error)?).map_err(error))
            .collect::<Result<_>>()?;
        Ok((pages, count))
    })
}

fn expression(tokens: &[String]) -> String {
    let mut seen = HashSet::new();
    tokens
        .iter()
        .filter(|s| seen.insert(*s))
        .take(64)
        .map(|s| format!("\"{}\"*", s.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

pub(super) fn search(project: &Path, q: &WikiQuery<'_>) -> Result<Vec<WikiHit>> {
    let tokens = search::tokenize(q.text);
    if tokens.is_empty() {
        return Err("wiki_empty_query".into());
    }
    let identity = q
        .cwd
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(project_key::identity_for);
    let filter = q.page_type.map(str::trim).filter(|s| !s.is_empty());
    let phrase = q.text.trim().to_lowercase();
    with_index(project, |db| {
        let mut stmt = db
            .prepare_cached(
                "
          SELECT docs.meta, chunks.id, bm25(terms, 8, 3, 1)
          FROM terms JOIN chunks ON chunks.id=terms.rowid JOIN docs ON docs.id=chunks.doc
          WHERE terms MATCH ? ORDER BY 3, chunks.id",
            )
            .map_err(error)?;
        let mut rows = stmt.query([expression(&tokens)]).map_err(error)?;
        let mut seen = HashSet::new();
        let mut hits = Vec::new();
        while let Some(row) = rows.next().map_err(error)? {
            let meta: frontmatter::WikiPageMeta =
                serde_json::from_str(&row.get::<_, String>(0).map_err(error)?).map_err(error)?;
            if !seen.insert(meta.path.clone())
                || !search::type_matches(
                    filter,
                    &meta.page_type,
                    meta.path.trim_start_matches("wiki/"),
                )
            {
                continue;
            }
            let stale = frontmatter::is_stale_status(&meta.status);
            if stale && !q.include_stale {
                continue;
            }
            let project_matched = identity
                .as_ref()
                .is_some_and(|i| project_key::matches(&meta.projects, i));
            let title = meta.title.to_lowercase();
            let rank = -row.get::<_, f64>(2).map_err(error)?;
            let mut score = (1000.0 * (rank * 1e6).ln_1p()).round() as i32;
            if title == phrase {
                score += 30000;
            } else if title.contains(&phrase) {
                score += 4000;
            }
            if project_matched {
                score += 2500;
            }
            if stale {
                score -= 4000;
            }
            hits.push((
                WikiHit {
                    path: meta.path,
                    title: meta.title,
                    score,
                    snippet: String::new(),
                    page_type: meta.page_type,
                    projects: meta.projects,
                    updated: meta.updated,
                    status: meta.status,
                    project_matched,
                },
                row.get::<_, i64>(1).map_err(error)?,
            ));
        }
        hits.sort_by(|a, b| b.0.score.cmp(&a.0.score).then(a.0.path.cmp(&b.0.path)));
        hits.truncate(q.limit.clamp(1, 50));
        let mut read = db
            .prepare_cached("SELECT body FROM chunks WHERE id=?")
            .map_err(error)?;
        hits.into_iter()
            .map(|(mut hit, id)| {
                let body: String = read.query_row([id], |r| r.get(0)).map_err(error)?;
                let lower = body.to_lowercase();
                let at = lower
                    .find(&phrase)
                    .or_else(|| tokens.iter().find_map(|t| lower.find(t)))
                    .unwrap_or(0);
                hit.snippet = search::snippet(&body, at);
                Ok(hit)
            })
            .collect()
    })
}

pub(super) fn graph_matches(project: &Path, text: &str) -> Result<Vec<String>> {
    let tokens = search::tokenize(text);
    if tokens.is_empty() {
        return Ok(vec![]);
    }
    with_index(project, |db| {
        let mut stmt = db
            .prepare_cached(
                "SELECT DISTINCT docs.path FROM terms
            JOIN chunks ON terms.rowid=chunks.id JOIN docs ON docs.id=chunks.doc
            WHERE terms MATCH ?",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([expression(&tokens).replace(" OR ", " AND ")], |r| r.get(0))
            .map_err(error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(error)
    })
}
