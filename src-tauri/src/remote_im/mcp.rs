//! stdio MCP that lets an agent send a WeCom proactive message.
//!
//! The script holds only the loopback token. Bot secrets stay in the host.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

pub const SCRIPT: &str = include_str!("../../../scripts/notify-mcp.mjs");
const SCRIPT_FILE: &str = "notify-mcp.mjs";
pub const SERVER_NAME: &str = "atlas-notify";
const CURSOR_SERVER_NAME: &str = "atlas-notify-cursor";
const CODEX_SERVER_NAME: &str = "atlas-notify-codex";
const CLAUDE_SERVER_NAME: &str = "atlas-notify-claude";
const ENDPOINT_ENV: &str = "GROK_APP_NOTIFY_ENDPOINT";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct McpSnippet {
    pub script_path: String,
    pub cursor_json: String,
    pub codex_toml: String,
    pub claude_json: String,
}

pub fn mcp_home() -> PathBuf {
    crate::paths::app_data_root().join("mcp").join("notify")
}

pub fn write_script(home: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(home).map_err(|e| format!("notify mcp home: {e}"))?;
    let dest = home.join(SCRIPT_FILE);
    let current = fs::read_to_string(&dest).unwrap_or_default();
    if current != SCRIPT {
        fs::write(&dest, SCRIPT).map_err(|e| format!("write notify mcp: {e}"))?;
    }
    Ok(dest)
}

/// ACP entry for a desktop agent. `None` until some WeCom bot has MCP send on.
pub fn mcp_server_acp_entry() -> Option<Value> {
    if !super::notify::any_mcp_enabled() {
        return None;
    }
    let script = write_script(&mcp_home()).ok()?;
    let endpoint = crate::session_api::endpoint_path();
    Some(json!({
        "name": SERVER_NAME,
        "command": resolve_node(),
        "args": [script.display().to_string()],
        "env": [{
            "name": ENDPOINT_ENV,
            "value": endpoint.display().to_string(),
        }],
    }))
}

/// Claude print mode wants env as an object, not the ACP name/value list.
pub fn claude_stdio_server() -> Option<(String, Value)> {
    if !super::notify::any_mcp_enabled() {
        return None;
    }
    let script = write_script(&mcp_home()).ok()?;
    let endpoint = crate::session_api::endpoint_path();
    Some((
        SERVER_NAME.to_string(),
        json!({
            "command": resolve_node(),
            "args": [script.display().to_string()],
            "env": { ENDPOINT_ENV: endpoint.display().to_string() },
        }),
    ))
}

#[allow(dead_code)]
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
    serde_json::to_string_pretty(&json!({ "mcpServers": { name: server } }))
        .map_err(|e| e.to_string())
}

fn codex_toml(node: &str, script: &str, endpoint: &str) -> String {
    format!(
        "[mcp_servers.{CODEX_SERVER_NAME}]\ncommand = {}\nargs = [{}]\n\n[mcp_servers.{CODEX_SERVER_NAME}.env]\n{ENDPOINT_ENV} = {}\n",
        toml_basic(node),
        toml_basic(script),
        toml_basic(endpoint),
    )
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

/// Spawn the script and confirm `notify_send` is listed. Used by diagnostics.
#[allow(dead_code)]
pub fn probe() -> Result<u32, String> {
    let script = write_script(&mcp_home()).map_err(|err| err)?;
    let endpoint = crate::session_api::endpoint_path();
    match handshake(&resolve_node(), &script, &endpoint) {
        Ok(count) => Ok(count),
        Err(HandshakeError::Node) => Err("node missing".into()),
        Err(HandshakeError::Tools) => Err("notify tools missing".into()),
        Err(HandshakeError::Other(err)) => Err(err),
    }
}

#[allow(dead_code)]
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
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"atlas-notify-probe","version":"0"}}}}}}"#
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
        return Err(HandshakeError::Other("no response".into()));
    }
    if !names.iter().any(|name| name == "notify_send") {
        return Err(HandshakeError::Tools);
    }
    Ok(names.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_use_a_cursor_name_distinct_from_the_acp_server() {
        let cursor = client_json(
            CURSOR_SERVER_NAME,
            "node",
            "notify-mcp.mjs",
            "endpoint.json",
            false,
        )
        .unwrap();
        assert!(cursor.contains("atlas-notify-cursor"));
        assert!(!cursor.contains("\"atlas-notify\""));
        let codex = codex_toml("node", "notify-mcp.mjs", "endpoint.json");
        assert!(codex.contains("[mcp_servers.atlas-notify-codex]"));
        let claude = client_json(
            CLAUDE_SERVER_NAME,
            "node",
            "notify-mcp.mjs",
            "endpoint.json",
            true,
        )
        .unwrap();
        assert!(claude.contains("atlas-notify-claude"));
    }

    #[test]
    fn script_exposes_send_and_states_the_reach_limit() {
        for tool in ["notify_channels", "notify_targets", "notify_send"] {
            assert!(SCRIPT.contains(&format!("name: \"{tool}\"")), "{tool}");
        }
        assert!(SCRIPT.contains("Personal WeChat is not connected"));
        assert!(SCRIPT.contains("messaged this bot"));
    }

    #[test]
    fn tools_list_frame_is_recognized() {
        let line = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"notify_send"}]}}"#;
        let names = tool_names_from_rpc(line).unwrap();
        assert_eq!(names, vec!["notify_send".to_string()]);
    }
}
