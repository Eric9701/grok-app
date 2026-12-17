//! Search App journal message bodies (messages.json) for sidebar content hits.
//!
//! Pure match/snippet helpers are unit-tested; `search_sessions` scans on-disk
//! journals with hard caps so the palette stays responsive.

use std::fs;
use std::path::Path;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::paths::session_dir;
use crate::store::{self, SessionMeta};

/// Max sessions to open on disk (most recently updated first).
const MAX_SESSIONS_SCAN: usize = 200;
/// Snippet half-window around the first match (chars).
const SNIPPET_RADIUS: usize = 48;
/// Max snippet length returned to the UI.
const SNIPPET_MAX: usize = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContentHit {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub message_id: String,
    /// First matching excerpt with optional ellipsis.
    pub snippet: String,
    /// How many user/assistant messages contain the query.
    pub match_count: u32,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub archived: bool,
}

/// Count matching user/assistant messages and build a snippet from the first hit.
/// Case-insensitive substring. Empty query → `None`.
#[cfg(test)]
pub fn match_messages<'a, I>(query: &str, messages: I) -> Option<(u32, String)>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let q_lower = q.to_lowercase();
    let mut match_count = 0u32;
    let mut first_snippet: Option<String> = None;

    for (role, content) in messages {
        if role != "user" && role != "assistant" {
            continue;
        }
        if content.is_empty() {
            continue;
        }
        let lower = content.to_lowercase();
        if let Some(byte_idx) = lower.find(&q_lower) {
            match_count = match_count.saturating_add(1);
            if first_snippet.is_none() {
                first_snippet = Some(make_snippet(content, byte_idx, q.len()));
            }
        }
    }

    if match_count == 0 {
        None
    } else {
        Some((match_count, first_snippet.unwrap_or_default()))
    }
}

/// Build a single-line snippet around a UTF-8 byte offset into `content`.
pub fn make_snippet(content: &str, match_byte_idx: usize, match_len: usize) -> String {
    // Clamp to char boundaries.
    let start_byte = floor_char_boundary(content, match_byte_idx);
    let end_byte = ceil_char_boundary(
        content,
        match_byte_idx.saturating_add(match_len).min(content.len()),
    );

    let prefix = &content[..start_byte];
    let matched = &content[start_byte..end_byte];
    let suffix = &content[end_byte..];

    let mut prefix_chars: Vec<char> = prefix.chars().rev().take(SNIPPET_RADIUS + 1).collect();
    prefix_chars.reverse();
    let suffix_chars: Vec<char> = suffix.chars().take(SNIPPET_MAX + 1).collect();
    let matched_chars: Vec<char> = matched.chars().collect();

    let take_pre = SNIPPET_RADIUS.min(prefix_chars.len());
    let pre_slice = &prefix_chars[prefix_chars.len().saturating_sub(take_pre)..];
    let lead_ellipsis = prefix_chars.len() > take_pre;

    let mut out = String::new();
    if lead_ellipsis {
        out.push('…');
    }
    out.extend(pre_slice.iter().copied());
    out.extend(matched_chars.iter().copied());

    let room = SNIPPET_MAX.saturating_sub(out.chars().count());
    let take_suf = room.min(suffix_chars.len()).min(SNIPPET_RADIUS + 16);
    out.extend(suffix_chars.iter().take(take_suf).copied());
    if suffix_chars.len() > take_suf {
        out.push('…');
    }

    // Collapse whitespace for a single-line palette row.
    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > SNIPPET_MAX {
        let trimmed: String = collapsed
            .chars()
            .take(SNIPPET_MAX.saturating_sub(1))
            .collect();
        format!("{trimmed}…")
    } else {
        collapsed
    }
}

fn floor_char_boundary(s: &str, i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    let mut i = i;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, i: usize) -> usize {
    if i >= s.len() {
        return s.len();
    }
    let mut i = i;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Scan recent App journals one message at a time.
pub fn search_sessions(query: &str, limit: usize) -> Vec<SessionContentHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let limit = limit.clamp(1, 50);
    let index = store::load_sessions_index();
    let mut hits = Vec::new();

    for meta in index.into_iter().take(MAX_SESSIONS_SCAN) {
        // Match sidebar default: hide archived from content hits.
        if meta.archived {
            continue;
        }
        if let Some(hit) = scan_session(&meta, q) {
            hits.push(hit);
            if hits.len() >= limit {
                break;
            }
        }
    }
    hits
}

// Deserialize one searchable row at a time. Ignore attachments, thoughts and
// other metadata, so a large journal need never be copied into the WebView.
#[derive(Deserialize)]
struct SearchRow {
    id: String,
    role: String,
    content: String,
}

fn scan(path: &Path, query: &str, mut hit: impl FnMut(String, &str, usize, usize)) -> Option<()> {
    use serde::de::{SeqAccess, Visitor};
    use serde::Deserializer;
    struct Rows<F>(F);
    impl<'de, F: FnMut(SearchRow)> Visitor<'de> for Rows<F> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("journal array")
        }
        fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<(), A::Error> {
            while let Some(row) = seq.next_element()? {
                (self.0)(row);
            }
            Ok(())
        }
    }

    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let reader = std::io::BufReader::new(fs::File::open(path).ok()?);
    serde_json::Deserializer::from_reader(reader)
        .deserialize_seq(Rows(|row: SearchRow| {
            if matches!(row.role.as_str(), "user" | "assistant") {
                let text = row.content.to_lowercase();
                let mut hits = text.match_indices(&q);
                if let Some((pos, _)) = hits.next() {
                    hit(row.id, &row.content, pos, 1 + hits.count());
                }
            }
        }))
        .ok()
}

pub fn find(id: &str, query: &str) -> Vec<(String, usize)> {
    let mut results = Vec::new();
    scan(
        &session_dir(id).join("messages.json"),
        query,
        |mid, _, _, n| results.push((mid, n)),
    );
    results
}

fn scan_session(meta: &SessionMeta, query: &str) -> Option<SessionContentHit> {
    let mut first = None;
    let mut match_count = 0;
    scan(
        &session_dir(&meta.id).join("messages.json"),
        query,
        |mid, content, pos, _| {
            match_count += 1;
            first.get_or_insert_with(|| (mid, make_snippet(content, pos, query.trim().len())));
        },
    )?;
    let (message_id, snippet) = first?;
    Some(SessionContentHit {
        id: meta.id.clone(),
        title: meta.title.clone(),
        project_id: meta.project_id.clone(),
        message_id,
        snippet,
        match_count,
        updated_at: meta.updated_at,
        archived: meta.archived,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_journal_returns_matching_message_and_occurrence_count() {
        let path = std::env::temp_dir().join(format!("search-{}.json", uuid::Uuid::new_v4()));
        fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!([
                {"id":"a","role":"user","content":"Needle needle"},
                {"id":"b","role":"tool","content":"needle"},
                {"id":"c","role":"assistant","content":"x".repeat(2200000)}
            ]))
            .unwrap(),
        )
        .unwrap();
        let mut hits = Vec::new();
        scan(&path, "needle", |id, _, pos, n| hits.push((id, pos, n))).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!(hits, vec![("a".to_string(), 0, 2)]);
    }

    #[test]
    fn empty_query_yields_none() {
        let msgs = [("user", "hello world")];
        assert!(match_messages("", msgs).is_none());
        assert!(match_messages("   ", msgs).is_none());
    }

    #[test]
    fn case_insensitive_substring() {
        let msgs = [
            ("user", "Please fix the Doctor reset button"),
            ("assistant", "Sure, I will patch it."),
            ("system", "doctor ignore me"),
        ];
        let (n, snip) = match_messages("doctor", msgs).expect("hit");
        // system role ignored; only user matches
        assert_eq!(n, 1);
        assert!(snip.to_lowercase().contains("doctor"));
    }

    #[test]
    fn counts_multiple_message_hits() {
        let msgs = [
            ("user", "alpha beta"),
            ("assistant", "reply without key"),
            ("user", "gamma beta again"),
            ("assistant", "BETA uppercase"),
        ];
        let (n, _) = match_messages("beta", msgs).expect("hit");
        assert_eq!(n, 3);
    }

    #[test]
    fn snippet_truncates_with_ellipsis() {
        let long_prefix = "word ".repeat(40);
        let content = format!("{long_prefix}TARGET rest of the message body continues here");
        let lower = content.to_lowercase();
        let idx = lower.find("target").unwrap();
        let snip = make_snippet(&content, idx, "TARGET".len());
        assert!(snip.contains("TARGET"));
        assert!(snip.starts_with('…'));
        assert!(snip.chars().count() <= SNIPPET_MAX + 1);
    }

    #[test]
    fn unicode_safe_snippet() {
        let content = "你好世界测试内容 TARGET 后面还有更多中文内容用于截断";
        let idx = content.find("TARGET").unwrap();
        let snip = make_snippet(content, idx, 6);
        assert!(snip.contains("TARGET"));
        assert!(!snip.is_empty());
    }

    #[test]
    fn search_sessions_empty_query() {
        assert!(search_sessions("", 10).is_empty());
    }
}
