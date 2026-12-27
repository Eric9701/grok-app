//! Page the compact or legacy pretty JSON array without parsing its prefix.
//! The cursor overlaps one row so an atomic rewrite cannot silently shift a page.
use crate::store::{self, ChatMessageStored as Row};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const SIZE: usize = 64;

#[derive(Serialize, Deserialize, Debug)]
pub struct Cursor {
    id: String,
    end: Option<u64>,
}

#[derive(Serialize, Debug)]
pub struct Page {
    rows: Vec<Row>,
    before: Option<Cursor>,
    after: Option<String>,
}

// Walk backwards from a known object end. A truncated first string or escape
// run only affects the incomplete leftmost row, which is never emitted.
fn ranges(buf: &[u8], limit: usize) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut quoted = false;
    let mut depth = 0usize;
    let mut end = 0;
    for (i, byte) in buf.iter().enumerate().rev() {
        match byte {
            b'"' => {
                if buf[..i].iter().rev().take_while(|&&c| c == b'\\').count() % 2 == 0 {
                    quoted = !quoted;
                }
            }
            b'}' if !quoted => {
                if depth == 0 {
                    end = i + 1;
                }
                depth += 1;
            }
            b'{' if !quoted && depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    found.push(i..end);
                    if found.len() == limit {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    found
}

fn tail(mut file: &File, before: Option<&Cursor>) -> Option<Page> {
    let len = file.metadata().ok()?.len();
    let end = match before {
        Some(c) => c.end?,
        None => len,
    };
    if end > len {
        return None;
    }
    let skip = usize::from(before.is_some());
    let mut size = end.min(64 * 1024);
    loop {
        let start = end - size;
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = vec![0; usize::try_from(size).ok()?];
        file.read_exact(&mut buf).ok()?;
        if before.is_none() && buf.iter().rev().find(|b| !b.is_ascii_whitespace()) != Some(&b']') {
            return None;
        }
        let spans = ranges(&buf, SIZE + skip);
        // Only inspect the separator before the page. The row immediately
        // outside the window may itself be a multi-megabyte tool result.
        let separator = spans.last().and_then(|span| {
            buf[..span.start]
                .iter()
                .rev()
                .find(|b| !b.is_ascii_whitespace())
        });
        if start > 0 && (spans.len() < SIZE + skip || separator.is_none()) {
            size = (size * 2).min(end);
            continue;
        }
        if let Some(c) = before {
            let anchor: Row = serde_json::from_slice(&buf[spans.first()?.clone()]).ok()?;
            if anchor.id != c.id {
                return None;
            }
        }
        let more = match separator {
            Some(b',') => true,
            Some(b'[') => false,
            _ => return None,
        };
        let page = spans.get(skip..spans.len().min(skip + SIZE))?;
        let first = page.last()?;
        // Parse the selected contiguous slice as an array (also checks separators).
        if first.start == 0 {
            return None;
        }
        buf[first.start - 1] = b'[';
        let last = page.first()?.end;
        buf.truncate(last);
        buf.push(b']');
        let rows: Vec<Row> = serde_json::from_slice(&buf[first.start - 1..]).ok()?;
        let before = more.then(|| Cursor {
            id: rows[0].id.clone(),
            end: Some(start + first.end as u64),
        });
        return Some(Page {
            rows,
            before,
            after: None,
        });
    }
}

// Random access and stale byte cursors resolve by message identity. Only the
// selected page crosses IPC, even for a jump to the very first turn.
fn select(
    rows: Vec<Row>,
    before: Option<Cursor>,
    around: Option<String>,
    after: Option<String>,
) -> Result<Page, String> {
    let index = |id: &str| {
        rows.iter()
            .position(|r| r.id == id)
            .ok_or("message not found")
    };
    let (start, end) = if let Some(id) = around {
        let start = index(&id)?.saturating_sub(SIZE / 2);
        (start, (start + SIZE).min(rows.len()))
    } else if let Some(id) = after {
        let start = index(&id)? + 1;
        (start, (start + SIZE).min(rows.len()))
    } else {
        let end = match before {
            Some(c) => index(&c.id)?,
            None => rows.len(),
        };
        (end.saturating_sub(SIZE), end)
    };
    let before = (start > 0 && start < end).then(|| Cursor {
        id: rows[start].id.clone(),
        end: None,
    });
    let after = (end < rows.len() && end > start).then(|| rows[end - 1].id.clone());
    Ok(Page {
        rows: rows.into_iter().skip(start).take(end - start).collect(),
        before,
        after,
    })
}

// Search a single file snapshot backwards. Retain only the neighboring
// pages, even if the match is thousands of turns from the tail.
fn locate(
    file: &File,
    target: &str,
    before: Option<Cursor>,
    around: Option<String>,
    after: Option<String>,
) -> Result<Page, String> {
    let mut cursor = None;
    let mut newer: Option<Page> = None;
    loop {
        let page = tail(file, cursor.as_ref()).ok_or("invalid journal page")?;
        if page.rows.iter().any(|row| row.id == target) {
            let mut earlier = None;
            let mut rows = if let Some(anchor) = page.before.as_ref() {
                let previous = tail(file, Some(anchor)).ok_or("invalid previous page")?;
                earlier = previous.before;
                previous.rows
            } else {
                Vec::new()
            };
            rows.extend(page.rows);
            let more = newer.as_ref().and_then(|p| p.after.clone());
            if let Some(next) = newer {
                rows.extend(next.rows);
            }
            let mut result = select(rows, before, around, after)?;
            // The selected slice can start/end exactly at our local buffer
            // boundaries even though the journal continues in that direction.
            if !result.rows.is_empty() {
                result.before = result.before.or(earlier);
                result.after = result.after.or(more);
            }
            return Ok(result);
        }
        if page.before.is_none() {
            return Err("message not found".into());
        }
        cursor = page.before;
        newer = Some(Page {
            after: if newer.is_some() {
                page.rows.last().map(|r| r.id.clone())
            } else {
                None
            },
            before: None,
            rows: page.rows,
        });
    }
}

pub fn load(
    id: &str,
    before: Option<Cursor>,
    around: Option<String>,
    after: Option<String>,
) -> Result<Page, String> {
    if crate::session_manager::continuity::dirty(id) {
        let mut rows = store::load_messages(id);
        crate::session_manager::continuity::overlay(id,&mut rows);
        return select(rows, before, around, after);
    }
    if let Ok(file) = File::open(crate::paths::session_dir(id).join("messages.json")) {
        if around.is_none() && after.is_none() {
            if let Some(page) = tail(&file, before.as_ref()) {
                return Ok(page);
            }
        }
        let target = around
            .as_ref()
            .or(after.as_ref())
            .or_else(|| before.as_ref().map(|c| &c.id))
            .cloned();
        if let Some(target) = target {
            return locate(&file, &target, before, around, after);
        }
    }
    // Preserve existing empty / corrupt journal recovery on initial open.
    select(store::load_messages(id), before, around, after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::Instant};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn fixture(n: usize, pretty: bool) -> Fixture {
        let path = std::env::temp_dir().join(format!("journal-{}.json", uuid::Uuid::new_v4()));
        let rows: Vec<_> = (0..n)
            .map(|i| Row {
                id: i.to_string(),
                content: format!(
                    "中文 😁 \\\\\" }} ] ,{{ \"id\" {}",
                    "x".repeat(if i == 110 { 130000 } else { 1024 })
                ),
                role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
                created_at: chrono::Utc::now(),
                thought: None,
                is_error: false,
                marker: None,
                attachments: Some(vec![store::MessageAttachmentStored {
                    path: "a}".into(),
                    name: "b".into(),
                    is_dir: false,
                }]),
            })
            .collect();
        fs::write(
            &path,
            if pretty {
                serde_json::to_vec_pretty(&rows)
            } else {
                serde_json::to_vec(&rows)
            }
            .unwrap(),
        )
        .unwrap();
        Fixture(path)
    }

    #[test]
    fn pages_cover_journal_in_order_with_nested_objects_and_escapes() {
        for pretty in [false, true] {
            let fixture = fixture(201, pretty);
            let mut before = None;
            let mut ids = Vec::new();
            loop {
                let page = tail(&File::open(&fixture.0).unwrap(), before.as_ref()).unwrap();
                assert!(page.rows.len() <= SIZE);
                ids.extend(page.rows.into_iter().rev().map(|r| r.id));
                before = page.before;
                if before.is_none() {
                    break;
                }
            }
            assert_eq!(
                ids,
                (0..201).rev().map(|i| i.to_string()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn random_access_crosses_page_boundaries_in_both_directions() {
        let f = fixture(300, false);
        let file = File::open(&f.0).unwrap();
        for target in ["0", "43", "44", "107", "108", "140", "210", "299"] {
            let page = locate(&file, target, None, Some(target.into()), None).unwrap();
            let start = page.rows.first().unwrap().id.parse::<usize>().unwrap();
            let end = start + page.rows.len();
            assert!(page.rows.iter().any(|r| r.id == target));
            assert_eq!(page.before.is_some(), start > 0);
            assert_eq!(page.after.is_some(), end < 300);
            if let Some(c) = page.before {
                let older = locate(&file, &start.to_string(), Some(c), None, None).unwrap();
                assert_eq!(older.rows.last().unwrap().id, (start - 1).to_string());
                assert_eq!(older.before.is_some(), start > SIZE);
            }
            if let Some(next) = page.after {
                let newer = locate(&file, &next, None, None, Some(next.clone())).unwrap();
                assert_eq!(newer.rows.first().unwrap().id, end.to_string());
                assert_eq!(newer.after.is_some(), end + SIZE < 300);
            }
        }
    }

    #[test]
    fn anchor_mismatch_and_target_navigation() {
        let f = fixture(201, false);
        let read = || serde_json::from_slice(&fs::read(&f.0).unwrap()).unwrap();
        let mut cursor = tail(&File::open(&f.0).unwrap(), None)
            .unwrap()
            .before
            .unwrap();
        cursor.id = "90".into();
        assert!(tail(&File::open(&f.0).unwrap(), Some(&cursor)).is_none());
        let prev = select(read(), Some(cursor), None, None).unwrap();
        assert_eq!(prev.rows.last().unwrap().id, "89");
        let page = select(read(), None, Some("90".into()), None).unwrap();
        assert_eq!(page.rows[32].id, "90");
        let next = select(read(), None, None, page.after).unwrap();
        assert_eq!(next.rows[0].id, "122");
        assert!(select(read(), None, Some("missing".into()), None).is_err());
    }

    #[test]
    #[ignore = "manual performance comparison"]
    fn benchmark_open() {
        let f = fixture(10000, false);
        for paged in [false, true] {
            let mut times = Vec::new();
            let mut bytes = 0;
            for _ in 0..11 {
                let t = Instant::now();
                let rows: Vec<Row> = if paged {
                    tail(&File::open(&f.0).unwrap(), None).unwrap().rows
                } else {
                    serde_json::from_str(&fs::read_to_string(&f.0).unwrap()).unwrap()
                };
                bytes = serde_json::to_vec(&rows).unwrap().len();
                times.push(t.elapsed());
            }
            times.sort();
            println!("paged={paged} median={:?} bytes={bytes}", times[5]);
        }
    }
}
