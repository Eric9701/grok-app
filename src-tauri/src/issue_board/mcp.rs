//! Stdio MCP for the issue ledger. The script talks to the loopback API.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

pub const SCRIPT: &str = include_str!("../../../scripts/issue-board-mcp.mjs");
const SCRIPT_FILE: &str = "issue-board-mcp.mjs";
pub const SERVER_NAME: &str = "atlas-issues";

/// Key used only in the Cursor snippet.
///
/// The desktop agent is spawned with `GROK_CURSOR_MCPS_ENABLED=false`. Atlas
/// CLI still treats every server name in `~/.cursor/mcp.json` as a Cursor
/// server and drops that same name from ACP `mcpServers`. Using `SERVER_NAME`
/// here removes the tools from AtlasBuddy while Cursor itself keeps working.
const CURSOR_SERVER_NAME: &str = "atlas-issues-cursor";
const CODEX_SERVER_NAME: &str = "atlas-issue-codex";
const CLAUDE_SERVER_NAME: &str = "atlas-issue-claude";
const ENDPOINT_ENV: &str = "GROK_APP_ISSUE_BOARD_ENDPOINT";
const ACTOR_ENV: &str = "ISSUE_BOARD_ACTOR";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSnippet {
    pub script_path: String,
    pub cursor_json: String,
    pub codex_toml: String,
    pub claude_json: String,
}

pub fn mcp_home() -> PathBuf {
    crate::paths::app_data_root()
        .join("mcp")
        .join("issue-board")
}

pub fn write_script(home: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(home).map_err(|e| format!("issue board mcp home: {e}"))?;
    let dest = home.join(SCRIPT_FILE);
    let current = fs::read_to_string(&dest).unwrap_or_default();
    if current != SCRIPT {
        fs::write(&dest, SCRIPT).map_err(|e| format!("write issue board mcp: {e}"))?;
    }
    Ok(dest)
}

pub fn mcp_server_acp_entry(actor: Option<&str>) -> Option<Value> {
    let script = write_script(&mcp_home()).ok()?;
    let endpoint = crate::session_api::endpoint_path();
    let mut env = vec![json!({
        "name": ENDPOINT_ENV,
        "value": endpoint.display().to_string(),
    })];
    if let Some(actor) = actor.map(str::trim).filter(|actor| !actor.is_empty()) {
        env.push(json!({ "name": ACTOR_ENV, "value": actor }));
    }
    Some(json!({
        "name": SERVER_NAME,
        "command": resolve_node(),
        "args": [script.display().to_string()],
        "env": env,
    }))
}

pub fn snippet() -> Result<McpSnippet, String> {
    let script = write_script(&mcp_home())?;
    let endpoint = crate::session_api::endpoint_path();
    let node = resolve_node();
    let script_text = script.display().to_string();
    let endpoint_text = endpoint.display().to_string();
    Ok(McpSnippet {
        script_path: script_text.clone(),
        cursor_json: client_json(
            CURSOR_SERVER_NAME,
            &node,
            &script_text,
            &endpoint_text,
            false,
        )?,
        codex_toml: codex_toml(&node, &script_text, &endpoint_text),
        claude_json: client_json(
            CLAUDE_SERVER_NAME,
            &node,
            &script_text,
            &endpoint_text,
            true,
        )?,
    })
}

fn client_json(
    name: &str,
    node: &str,
    script: &str,
    endpoint: &str,
    stdio: bool,
) -> Result<String, String> {
    let server = if stdio {
        json!({
            "type": "stdio",
            "command": node,
            "args": [script],
            "env": { ENDPOINT_ENV: endpoint },
        })
    } else {
        json!({
            "command": node,
            "args": [script],
            "env": { ENDPOINT_ENV: endpoint },
        })
    };
    let body = json!({ "mcpServers": { name: server } });
    serde_json::to_string_pretty(&body).map_err(|e| e.to_string())
}

fn codex_toml(node: &str, script: &str, endpoint: &str) -> String {
    format!(
        "[mcp_servers.{CODEX_SERVER_NAME}]\ncommand = {}\nargs = [{}]\n\n[mcp_servers.{CODEX_SERVER_NAME}.env]\n{ENDPOINT_ENV} = {}\n",
        toml_basic(node),
        toml_basic(script),
        toml_basic(endpoint),
    )
}

/// Claude print mode reads this file; it does not take MCP servers from `session/new`.
pub fn write_claude_config(actor: &str, project_cwd: &str) -> Result<PathBuf, String> {
    let script = write_script(&mcp_home())?;
    let endpoint = crate::session_api::endpoint_path();
    let safe: String = actor
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .take(80)
        .collect();
    let path = mcp_home().join(format!("claude-{safe}.json"));
    let mut servers = serde_json::Map::new();
    servers.insert(
        SERVER_NAME.to_string(),
        json!({
            "command": resolve_node(),
            "args": [script.display().to_string()],
            "env": {
                ENDPOINT_ENV: endpoint.display().to_string(),
                ACTOR_ENV: actor,
            }
        }),
    );
    if let Some((name, value)) = crate::wiki::mcp::claude_stdio_server(Some(project_cwd)) {
        servers.insert(name, value);
    }
    if let Some((name, value)) = crate::remote_im::mcp::claude_stdio_server() {
        servers.insert(name, value);
    }
    let body = json!({ "mcpServers": servers });
    fs::write(
        &path,
        serde_json::to_vec_pretty(&body).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(path)
}

fn toml_basic(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn resolve_node() -> String {
    static NODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NODE.get_or_init(|| crate::official_aux::which_node().unwrap_or_else(|| "node".into()))
        .clone()
}

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(4);

/// What the task page shows for `atlas-issues`. `live` is empty until a reconnect.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub tone: String,
    pub code: String,
    pub detail: String,
    pub node: String,
    pub script_path: String,
    pub tool_count: u32,
    pub live: String,
}

impl McpStatus {
    fn problem(code: &str, detail: impl Into<String>, node: &str, script: &str) -> Self {
        Self {
            tone: "error".into(),
            code: code.into(),
            detail: detail.into(),
            node: node.into(),
            script_path: script.into(),
            tool_count: 0,
            live: String::new(),
        }
    }

    fn ready(node: &str, script: &str, tool_count: u32) -> Self {
        Self {
            tone: "ok".into(),
            code: "ready".into(),
            detail: String::new(),
            node: node.into(),
            script_path: script.into(),
            tool_count,
            live: String::new(),
        }
    }
}

/// Start the stdio server, list its tools, then stop it.
///
/// This says whether the server can start. An already-open chat still needs
/// reconnect before it sees the tools again.
pub fn probe() -> McpStatus {
    if !crate::feature_mask::issue_board_allowed() {
        return McpStatus::problem("forbidden", "", "", "");
    }
    let node = resolve_node();
    let script = match write_script(&mcp_home()) {
        Ok(path) => path,
        Err(err) => return McpStatus::problem("script_failed", clip(&err), &node, ""),
    };
    let script_text = script.display().to_string();
    let endpoint = crate::session_api::endpoint_path();
    if let Err(code) = read_endpoint_code(&endpoint) {
        return McpStatus::problem(code, "", &node, &script_text);
    }
    match handshake(&node, &script, &endpoint) {
        Ok(count) => McpStatus::ready(&node, &script_text, count),
        Err(HandshakeError::Node) => McpStatus::problem("node_missing", "", &node, &script_text),
        Err(HandshakeError::Tools) => McpStatus::problem("tools_missing", "", &node, &script_text),
        Err(HandshakeError::Other(err)) => {
            McpStatus::problem("handshake_failed", clip(&err), &node, &script_text)
        }
    }
}

pub(crate) fn endpoint_json_code(raw: &str) -> Result<(), &'static str> {
    let value: Value = serde_json::from_str(raw).map_err(|_| "endpoint_missing")?;
    let url = value
        .get("url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let token = value
        .get("token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if url.is_empty() || token.is_empty() {
        Err("endpoint_missing")
    } else {
        Ok(())
    }
}

fn read_endpoint_code(path: &Path) -> Result<(), &'static str> {
    let raw = fs::read_to_string(path).map_err(|_| "endpoint_missing")?;
    endpoint_json_code(&raw)
}

pub(crate) fn tool_names_from_rpc(line: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    let tools = value.pointer("/result/tools")?.as_array()?;
    Some(
        tools
            .iter()
            .filter_map(|tool| tool.get("name")?.as_str().map(str::to_string))
            .collect(),
    )
}

enum HandshakeError {
    Node,
    Tools,
    Other(String),
}

fn handshake(node: &str, script: &Path, endpoint: &Path) -> Result<u32, HandshakeError> {
    let mut child = crate::process_util::command(node)
        .arg(script)
        .env(ENDPOINT_ENV, endpoint)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                HandshakeError::Node
            } else {
                HandshakeError::Other(err.to_string())
            }
        })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| HandshakeError::Other("stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| HandshakeError::Other("stdout".into()))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = Vec::new();
        let reader = BufReader::new(stdout);
        for line in reader.lines().take(12) {
            match line {
                Ok(text) => {
                    let done = tool_names_from_rpc(&text).is_some();
                    lines.push(text);
                    if done {
                        break;
                    }
                }
                Err(err) => {
                    lines.push(err.to_string());
                    break;
                }
            }
        }
        let _ = tx.send(lines);
    });
    let wrote = writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"atlas-issues-probe","version":"0"}}}}}}"#
    )
    .and_then(|_| writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#))
    .and_then(|_| {
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#
        )
    })
    .and_then(|_| stdin.flush());
    drop(stdin);
    let lines = if wrote.is_err() {
        Vec::new()
    } else {
        rx.recv_timeout(HANDSHAKE_TIMEOUT).unwrap_or_default()
    };
    let _ = child.kill();
    let _ = child.wait();
    if let Err(err) = wrote {
        return Err(HandshakeError::Other(err.to_string()));
    }
    let mut names = Vec::new();
    for line in &lines {
        if let Some(found) = tool_names_from_rpc(line) {
            names = found;
            break;
        }
    }
    if names.is_empty() {
        let detail = lines
            .iter()
            .find(|line| !line.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "no response".into());
        return Err(HandshakeError::Other(detail));
    }
    if !names.iter().any(|name| name == "issue_create") {
        return Err(HandshakeError::Tools);
    }
    Ok(names.len() as u32)
}

fn clip(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
        .collect();
    let trimmed = flat.trim();
    let mut out: String = trimmed.chars().take(160).collect();
    if trimmed.chars().count() > 160 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_snippets_use_distinct_client_names() {
        let cursor = client_json(
            CURSOR_SERVER_NAME,
            "node",
            "script.mjs",
            "endpoint.json",
            false,
        )
        .unwrap();
        assert!(cursor.contains("atlas-issues-cursor"));
        assert!(!cursor.contains("atlas-issue-codex"));
        let codex = codex_toml("node", "script.mjs", "endpoint.json");
        assert!(codex.contains("[mcp_servers.atlas-issue-codex]"));
        assert!(codex.contains("[mcp_servers.atlas-issue-codex.env]"));
        assert!(!codex.contains("atlas-issues"));
        let claude = client_json(
            CLAUDE_SERVER_NAME,
            "node",
            "script.mjs",
            "endpoint.json",
            true,
        )
        .unwrap();
        assert!(claude.contains("atlas-issue-claude"));
        assert!(claude.contains("\"type\": \"stdio\""));
    }

    #[test]
    fn script_names_the_tools() {
        for tool in [
            "issue_projects",
            "issue_list",
            "issue_get",
            "issue_create",
            "issue_comment",
            "issue_assign",
            "issue_project",
            "issue_status",
            "issue_agents",
            "issue_categories",
            "issue_category",
        ] {
            assert!(SCRIPT.contains(tool), "missing {tool}");
        }
        assert!(SCRIPT.contains("allow_duplicate"));
        assert!(SCRIPT.contains("does not mark the issue done"));
        for tool in [
            "issue_projects",
            "issue_agents",
            "issue_list",
            "issue_get",
            "issue_categories",
        ] {
            let at = SCRIPT.find(&format!("name: \"{tool}\",")).expect(tool);
            let window = &SCRIPT[at..SCRIPT.len().min(at + 220)];
            assert!(
                window.contains("readOnlyHint: true"),
                "{tool} must be read-only so Cursor Ask mode can call it"
            );
        }
        for tool in [
            "issue_create",
            "issue_comment",
            "issue_assign",
            "issue_project",
            "issue_status",
            "issue_category",
        ] {
            let at = SCRIPT.find(&format!("name: \"{tool}\",")).expect(tool);
            let window = &SCRIPT[at..SCRIPT.len().min(at + 220)];
            assert!(
                window.contains("readOnlyHint: false"),
                "{tool} must stay writable"
            );
        }
    }

    #[test]
    fn endpoint_json_requires_url_and_token() {
        assert_eq!(
            endpoint_json_code(r#"{"url":"http://127.0.0.1:9","token":"t"}"#),
            Ok(())
        );
        assert_eq!(
            endpoint_json_code(r#"{"url":"http://127.0.0.1:9"}"#),
            Err("endpoint_missing")
        );
        assert_eq!(endpoint_json_code("not json"), Err("endpoint_missing"));
    }

    #[test]
    fn tool_names_come_from_the_tools_list_result() {
        let line = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"issue_create"},{"name":"issue_list"}]}}"#;
        assert_eq!(
            tool_names_from_rpc(line),
            Some(vec!["issue_create".into(), "issue_list".into()])
        );
        assert!(tool_names_from_rpc(
            r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05"}}"#
        )
        .is_none());
    }

    #[test]
    fn status_detail_does_not_keep_a_token() {
        let status = McpStatus::problem("handshake_failed", "connection reset", "node", "script");
        assert!(!status.detail.contains("token"));
        assert_eq!(status.live, "");
        assert_eq!(status.tone, "error");
    }
}
