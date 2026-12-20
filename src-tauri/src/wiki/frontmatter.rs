//! The small frontmatter block this knowledge base actually writes.
//!
//! Only the keys the compile step and search share are read. Anything else is ignored.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub title: String,
    pub page_type: String,
    pub projects: Vec<String>,
    pub updated: String,
    pub status: String,
    pub sources: Vec<String>,
    pub related: Vec<String>,
}

pub fn parse(content: &str) -> FrontMatter {
    let Some(body) = frontmatter_body(content) else {
        return FrontMatter::default();
    };
    let mut out = FrontMatter::default();
    let lines: Vec<&str> = body.split('\n').collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let Some((key, value)) = split_key(line) else {
            index += 1;
            continue;
        };
        index += 1;
        let values = if value.is_empty() {
            let (list, next) = read_list(&lines, index);
            index = next;
            list
        } else {
            inline_values(&value)
        };
        match key.as_str() {
            "title" => out.title = first_text(&values),
            "type" => out.page_type = first_text(&values),
            "updated" => out.updated = first_text(&values),
            "status" => out.status = first_text(&values).to_ascii_lowercase(),
            "projects" => out.projects = values,
            "sources" => out.sources = values,
            "related" => out.related = values,
            _ => {}
        }
    }
    out
}

/// Prefer the frontmatter title, then the first heading.
pub fn title_of(content: &str, rel: &str) -> String {
    let front = parse(content);
    if !front.title.trim().is_empty() {
        return front.title.trim().to_string();
    }
    for line in content.lines() {
        if let Some(rest) = line.trim().strip_prefix("# ") {
            if !rest.trim().is_empty() {
                return rest.trim().to_string();
            }
        }
    }
    rel.rsplit('/')
        .next()
        .unwrap_or(rel)
        .trim_end_matches(".md")
        .to_string()
}

pub fn is_stale_status(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("stale")
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiPageMeta {
    pub path: String,
    pub title: String,
    pub page_type: String,
    pub projects: Vec<String>,
    pub updated: String,
    pub status: String,
}

pub fn meta_for(path: &str, content: &str) -> WikiPageMeta {
    let front = parse(content);
    let folder = path
        .trim_start_matches("wiki/")
        .split('/')
        .next()
        .unwrap_or("");
    WikiPageMeta {
        path: path.to_string(),
        title: title_of(content, path),
        page_type: if front.page_type.is_empty() {
            folder.to_string()
        } else {
            front.page_type
        },
        projects: front.projects,
        updated: front.updated,
        status: if front.status.is_empty() {
            "active".into()
        } else {
            front.status
        },
    }
}

pub(super) fn without_header(content: &str) -> &str {
    let Some(header) = frontmatter_body(content) else {
        return content;
    };
    let text = content.trim_start_matches('\u{feff}');
    let start = if text.starts_with("---\r\n") { 5 } else { 4 };
    text[start + header.len() + 4..].trim_start_matches(['\r', '\n'])
}

fn frontmatter_body(content: &str) -> Option<&str> {
    let text = content.trim_start_matches('\u{feff}');
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---")?;
    Some(&rest[..end])
}

fn split_key(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
        return None;
    }
    let (key, value) = trimmed.split_once(':')?;
    let key = key.trim().to_ascii_lowercase();
    if key.is_empty() || key.contains(' ') {
        return None;
    }
    Some((key, value.trim().to_string()))
}

fn inline_values(value: &str) -> Vec<String> {
    let text = unquote(value.trim());
    if text.is_empty() || text == "[]" {
        return Vec::new();
    }
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(text.as_str());
    if text.starts_with('[') {
        return inner
            .split(',')
            .map(|part| unquote(part.trim()))
            .filter(|part| !part.is_empty())
            .collect();
    }
    vec![text]
}

fn read_list(lines: &[&str], mut index: usize) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    while index < lines.len() {
        let trimmed = lines[index].trim();
        let Some(item) = trimmed.strip_prefix("- ") else {
            break;
        };
        let item = unquote(item.trim());
        if !item.is_empty() {
            out.push(item);
        }
        index += 1;
    }
    (out, index)
}

fn first_text(values: &[String]) -> String {
    values.first().cloned().unwrap_or_default()
}

fn unquote(value: &str) -> String {
    let text = value.trim();
    if text.len() >= 2 {
        let bytes = text.as_bytes();
        if (bytes[0] == b'"' && bytes[text.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[text.len() - 1] == b'\'')
        {
            return text[1..text.len() - 1].trim().to_string();
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scalar_and_list_fields() {
        let text = "---\ntitle: Pump\ntype: pitfall\nstatus: Stale\nupdated: 2026-01-01\nprojects:\n  - owner/repo\n  - E:/notes\nsources: raw/issues/T-1.md\nrelated: [decisions/one]\n---\n\n# Ignored\n";
        let front = parse(text);
        assert_eq!(front.title, "Pump");
        assert_eq!(front.page_type, "pitfall");
        assert_eq!(front.status, "stale");
        assert_eq!(front.updated, "2026-01-01");
        assert_eq!(
            front.projects,
            vec!["owner/repo".to_string(), "E:/notes".into()]
        );
        assert_eq!(front.sources, vec!["raw/issues/T-1.md".to_string()]);
        assert_eq!(front.related, vec!["decisions/one".to_string()]);
        assert!(is_stale_status(&front.status));
        assert_eq!(title_of("no front\n# Heading\n", "wiki/a.md"), "Heading");
    }
}
