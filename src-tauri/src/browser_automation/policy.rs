//! Origin and redaction rules for the first automation release.
//! Manual browsing keeps its wider URL rules; this module is stricter.

use url::Url;

const READ_TTL_SECS: u64 = 600;

pub fn read_ttl_secs() -> u64 {
    READ_TTL_SECS
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    #[default]
    Local,
    Trusted,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    Read,
    Interact,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SiteRule {
    pub pattern: String,
    pub access: Access,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SitePolicy {
    pub scope: Scope,
    pub sites: Vec<SiteRule>,
}

fn local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// Normalize without deciding eligibility. Only the settings policy can grant access.
pub fn page_origin(raw: &str) -> Result<String, &'static str> {
    let url = Url::parse(raw.trim()).map_err(|_| "ORIGIN_DENIED")?;
    origin_of(&url)
}

fn origin_of(url: &Url) -> Result<String, &'static str> {
    let host = url.host_str().ok_or("ORIGIN_DENIED")?;
    let port = url.port_or_known_default().ok_or("ORIGIN_DENIED")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || port == 0
        || host.ends_with('.')
        || host.ends_with(".localhost")
        || host.contains('*')
        || matches!(host, "tauri" | "ipc" | "asset")
    {
        return Err("ORIGIN_DENIED");
    }
    if !local(host) {
        let ip = match url.host() {
            Some(url::Host::Ipv4(addr)) => Some(std::net::IpAddr::V4(addr)),
            Some(url::Host::Ipv6(addr)) => Some(addr.to_canonical()),
            _ => None,
        };
        if ip.is_some_and(|addr| addr.is_unspecified() || addr.is_loopback() || addr.is_multicast())
        {
            return Err("ORIGIN_DENIED");
        }
    }
    Ok(format!("{}://{}:{}", url.scheme(), host, port))
}

// Settings contain origins, never paths, credentials, queries or fragments.
fn normalize_pattern(raw: &str) -> Result<String, &'static str> {
    let raw = raw.trim().strip_suffix('/').unwrap_or(raw.trim());
    let (scheme, authority) = raw.split_once("://").unwrap_or(("https", raw));
    let wildcard = authority.starts_with("*.");
    let authority = authority.strip_prefix("*.").unwrap_or(authority);
    if authority.is_empty()
        || authority.contains(['/', '\\', '@', '?', '#', '*', '%'])
        || authority.chars().any(char::is_whitespace)
        || authority.ends_with(':')
        || !matches!(scheme.to_ascii_lowercase().as_str(), "https" | "http")
    {
        return Err("ORIGIN_DENIED");
    }
    let url = Url::parse(&format!("{scheme}://{authority}")).map_err(|_| "ORIGIN_DENIED")?;
    let origin = origin_of(&url)?;
    let host = url.host_str().ok_or("ORIGIN_DENIED")?;
    if local(host) {
        return Err("ORIGIN_DENIED");
    }
    if wildcard {
        if url.domain().is_none() || !host.contains('.') || host.split('.').any(str::is_empty) {
            return Err("ORIGIN_DENIED");
        }
        return Ok(origin.replacen("://", "://*.", 1));
    }
    Ok(origin)
}

impl SitePolicy {
    pub fn normalize(&mut self) -> Result<(), &'static str> {
        let mut seen = std::collections::HashSet::new();
        for site in &mut self.sites {
            site.pattern = normalize_pattern(&site.pattern)?;
            if !seen.insert(site.pattern.clone()) {
                return Err("ORIGIN_DENIED");
            }
        }
        Ok(())
    }

    /// Return the access ceiling and whether the user can save a new exact rule.
    pub fn access(&self, origin: &str) -> Option<(Access, bool)> {
        let url = Url::parse(origin).ok()?;
        let normalized = origin_of(&url).ok()?;
        if local(url.host_str()?) {
            return Some((Access::Interact, false));
        }
        if self.scope == Scope::Local {
            return None;
        }
        let mut matched = false;
        for site in &self.sites {
            let pattern = normalize_pattern(&site.pattern).ok()?;
            let matches = if let Some((scheme, suffix)) = pattern.split_once("://*.") {
                // The suffix includes the port. The dot excludes both the apex and lookalikes.
                let (_, authority) = normalized.split_once("://")?;
                scheme == url.scheme()
                    && authority
                        .strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.'))
            } else {
                normalized == pattern
            };
            if matches {
                if site.access == Access::Read {
                    return Some((Access::Read, false));
                }
                matched = true;
            }
        }
        (matched || self.scope == Scope::All).then_some((Access::Interact, !matched))
    }
}

/// Resolve a same-origin path. Rejects scheme-relative and off-origin results.
pub fn same_origin_url(current: &str, path: &str) -> Result<String, &'static str> {
    let path = path.trim();
    if path.is_empty()
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains('\\')
        || path.contains(':')
    {
        return Err("ORIGIN_DENIED");
    }
    let base = Url::parse(current).map_err(|_| "ORIGIN_DENIED")?;
    let origin = origin_of(&base)?;
    let next = base.join(path).map_err(|_| "ORIGIN_DENIED")?;
    if origin_of(&next)? != origin {
        return Err("ORIGIN_DENIED");
    }
    Ok(next.to_string())
}

pub fn redact_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(skip) = secret_span(&lower, i) {
            out.push_str("[redacted]");
            i += skip;
            continue;
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn secret_span(lower: &str, start: usize) -> Option<usize> {
    let rest = lower.get(start..)?;
    const KEYS: &[&str] = &[
        "authorization",
        "api_key",
        "api-key",
        "apikey",
        "password",
        "passwd",
        "secret",
        "token",
        "bearer ",
    ];
    for key in KEYS {
        if rest.starts_with(key) {
            let after = start + key.len();
            let tail = lower.get(after..).unwrap_or("");
            let lead = tail
                .chars()
                .take_while(|c| c.is_whitespace() || *c == ':' || *c == '=')
                .count();
            if lead == 0 && *key != "bearer " {
                continue;
            }
            let mut value_at = after + tail.chars().take(lead).map(|c| c.len_utf8()).sum::<usize>();
            if lower[value_at..].starts_with("bearer ") {
                value_at += 7;
            }
            let value = lower.get(value_at..).unwrap_or("");
            let value_len = value
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
                .map(|c| c.len_utf8())
                .sum::<usize>();
            if value_len == 0 {
                continue;
            }
            return Some(value_at + value_len - start);
        }
    }
    if rest.starts_with("eyj") {
        let len = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_' || *c == '-')
            .map(|c| c.len_utf8())
            .sum::<usize>();
        if len >= 20 {
            return Some(len);
        }
    }
    None
}

pub fn sensitive_name(name: &str, kind: &str) -> bool {
    let kind = kind.to_ascii_lowercase();
    if kind == "password" || kind == "file" || kind == "hidden" {
        return true;
    }
    let n = name.to_ascii_lowercase();
    n.contains("password")
        || n.contains("passwd")
        || n.contains("secret")
        || n.contains("token")
        || n.contains("otp")
        || n.contains("cvv")
}

pub fn clip_chars(input: &str, max: usize) -> String {
    input.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_origins_normalize_port_and_reject_credentials() {
        let loopback_origin = |raw: &str| {
            SitePolicy::default()
                .access(raw)
                .ok_or(())
                .and_then(|_| page_origin(raw).map_err(|_| ()))
        };
        assert_eq!(
            loopback_origin("http://localhost:5173/login").unwrap(),
            "http://localhost:5173"
        );
        assert_eq!(
            loopback_origin("http://127.0.0.1/").unwrap(),
            "http://127.0.0.1:80"
        );
        assert_eq!(
            loopback_origin("http://[::1]:8080/a").unwrap(),
            "http://[::1]:8080"
        );
        assert!(loopback_origin("http://user:pw@localhost:5173/").is_err());
        assert!(loopback_origin("https://example.com").is_err());
        assert!(loopback_origin("file:///tmp/x").is_err());
        assert!(loopback_origin("//localhost/x").is_err());
        assert!(loopback_origin("http://127.0.0.1.evil.com/").is_err());
    }

    #[test]
    fn trusted_rules_pin_scheme_port_and_subdomains() {
        let mut policy: SitePolicy = serde_json::from_str(
            r#"{"scope":"trusted","sites":[
            {"pattern":"*.Example.org","access":"read"},
            {"pattern":"https://test.example.org","access":"interact"},
            {"pattern":"http://192.168.0.4:8080","access":"interact"}]}"#,
        )
        .unwrap();
        policy.normalize().unwrap();
        assert_eq!(policy.sites[0].pattern, "https://*.example.org:443");
        for raw in [
            "https://example.org",
            "https://badexample.org",
            "https://test.example.org.evil",
            "http://test.example.org",
            "https://test.example.org:444",
            "http://192.168.0.4",
        ] {
            assert_eq!(policy.access(raw), None, "{raw}");
        }
        assert_eq!(
            policy.access("https://test.example.org"),
            Some((Access::Read, false))
        );
        assert_eq!(
            policy.access("http://192.168.0.4:8080"),
            Some((Access::Interact, false))
        );
        policy.scope = Scope::All;
        assert_eq!(
            policy.access("https://a.b.example.org"),
            Some((Access::Read, false))
        );
        assert_eq!(
            policy.access("https://another.org"),
            Some((Access::Interact, true))
        );
        for raw in [
            "file:///a",
            "data:text/html,a",
            "tauri://localhost",
            "http://tauri.localhost",
            "https://user:pw@example.org",
            "http://0.0.0.0",
            "http://127.0.0.2",
            "http://[::ffff:127.0.0.1]",
        ] {
            assert_eq!(policy.access(raw), None, "{raw}");
        }
        for raw in [
            "*",
            "*.com",
            "*test.example.org",
            "https://a.org/a",
            "https://a.org?key",
            "*.127.0.0.1",
            "http://localhost",
            "foo@a.org",
            "https://a.org:0",
        ] {
            assert!(normalize_pattern(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn navigation_stays_on_the_granted_origin() {
        let next = same_origin_url("http://localhost:5173/login", "/app").unwrap();
        assert!(next.starts_with("http://localhost:5173/app"));
        assert!(same_origin_url("http://localhost:5173/login", "https://evil.test").is_err());
        assert!(same_origin_url("http://localhost:5173/login", "//evil.test").is_err());
        assert!(same_origin_url("http://127.0.0.1:5173/a", "http://127.0.0.1:9/a").is_err());
    }

    #[test]
    fn redaction_hides_assignments_and_jwt_like_text() {
        let raw = "token=super-secret password: hunter2 eyJhbGciOiJub25lIn0.payload";
        let clean = redact_text(raw);
        assert!(!clean.contains("super-secret"));
        assert!(!clean.contains("hunter2"));
        assert!(!clean.contains("eyJhbGci"));
        assert!(clean.contains("[redacted]"));
    }
}
