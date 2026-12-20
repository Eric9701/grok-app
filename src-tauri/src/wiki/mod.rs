//! Wiki engine: project pages, keyword search, and a one-shot model call.
//!
//! The desktop session, Relay, and `~/.atlas` writes stay outside this module.

mod complete;
mod export_issue;
mod frontmatter;
mod gate;
mod index;
mod ingest;
mod lint;
pub(crate) mod mcp;
mod path;
mod project_key;
mod scaffold;
mod search;
mod session_config;
mod sessions;
mod usage;

pub(crate) use frontmatter::WikiPageMeta;
pub(crate) use mcp::mcp_server_acp_entry;

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

pub use complete::{
    clamp_wiki_compile_timeout_min, clamp_wiki_compile_turns, headless_args, resolve_model_id,
    WikiUsage, DEFAULT_WIKI_COMPILE_TIMEOUT_MIN,
};
pub use gate::{WikiOpen, WikiPageInput, WikiText};
pub use lint::WikiLint;
pub use path::{user_path, user_path_string};
pub use search::WikiHit;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiComplete {
    pub text: String,
    pub model_id: String,
    pub usage: Option<WikiUsage>,
}

#[tauri::command]
pub fn wiki_open(project: String) -> Result<WikiOpen, String> {
    gate::open(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_read(project: String, path: String) -> Result<WikiText, String> {
    gate::read(PathBuf::from(project).as_path(), &path)
}

#[tauri::command]
pub fn wiki_read_pages(project: String, paths: Vec<String>) -> Result<Vec<WikiText>, String> {
    gate::read_pages(PathBuf::from(project).as_path(), &paths)
}

#[tauri::command]
pub fn wiki_write_pages(
    project: String,
    pages: Vec<WikiPageInput>,
    allow_overwrite: Option<bool>,
) -> Result<Vec<String>, String> {
    gate::write_pages(
        PathBuf::from(project).as_path(),
        &pages,
        allow_overwrite.unwrap_or(false),
    )
}

#[tauri::command]
pub fn wiki_remove_page(project: String, path: String) -> Result<(), String> {
    gate::remove_page(PathBuf::from(project).as_path(), &path)
}

#[tauri::command]
pub async fn wiki_list(project: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = PathBuf::from(&project);
        scaffold::ensure_root_guides(root.as_path())?;
        lint::list_pages(root.as_path())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn wiki_graph_pages(project: String) -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(move || index::graph(std::path::Path::new(&project)))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn wiki_graph_matches(project: String, query: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        index::graph_matches(std::path::Path::new(&project), &query)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn wiki_list_raw(project: String) -> Result<Vec<String>, String> {
    lint::list_raw(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_list_dirs(project: String) -> Result<Vec<String>, String> {
    lint::list_dirs(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_scaffold(parent: String, name: String, template: String) -> Result<String, String> {
    scaffold::scaffold(PathBuf::from(parent).as_path(), &name, &template)
        .map(|path| path::user_path(&path))
}

#[tauri::command]
pub fn wiki_init(project: String, template: String) -> Result<String, String> {
    scaffold::init_existing(PathBuf::from(project).as_path(), &template)
        .map(|path| {
            index::invalidate(&path);
            path::user_path(&path)
        })
}

#[tauri::command]
pub fn wiki_import_files(project: String, paths: Vec<String>) -> Result<Vec<String>, String> {
    scaffold::import_files(PathBuf::from(project).as_path(), &paths)
}

#[tauri::command]
pub async fn wiki_import_url(project: String, url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        scaffold::import_url(PathBuf::from(project).as_path(), &url)
    })
    .await
    .map_err(|_| "wiki_import_url".to_string())?
}

#[tauri::command]
pub fn wiki_remove_raw(project: String, path: String) -> Result<(), String> {
    scaffold::remove_raw(PathBuf::from(project).as_path(), &path)
}

#[tauri::command]
pub async fn wiki_lint(project: String) -> Result<WikiLint, String> {
    tauri::async_runtime::spawn_blocking(move || lint::lint(PathBuf::from(project).as_path()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn wiki_search(
    project: String,
    query: String,
    limit: Option<u32>,
    cwd: Option<String>,
    page_type: Option<String>,
    include_stale: Option<bool>,
) -> Result<Vec<WikiHit>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        search::search(
            PathBuf::from(project).as_path(),
            search::WikiQuery {
                text: &query,
                limit: limit.unwrap_or(8) as usize,
                cwd: cwd.as_deref(),
                page_type: page_type.as_deref(),
                include_stale: include_stale.unwrap_or(false),
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) struct DefaultLibrary {
    pub name: String,
    pub path: PathBuf,
}

pub(crate) fn agent_default_dir() -> Result<DefaultLibrary, String> {
    if !crate::feature_mask::wiki_allowed() {
        return Err("forbidden".into());
    }
    let settings = crate::store::load_settings();
    let Some(library) = settings
        .wiki_libraries
        .iter()
        .find(|item| item.agent_default && !item.path.trim().is_empty())
    else {
        return Err("wiki_no_default".into());
    };
    Ok(DefaultLibrary {
        name: library.name.clone(),
        path: path::require_project(PathBuf::from(&library.path).as_path())?,
    })
}

pub(crate) fn list_page_meta(
    project: &std::path::Path,
    offset: usize,
    limit: usize,
) -> Result<(Vec<WikiPageMeta>, usize), String> {
    if let Ok(result) = index::list(project, offset, limit) {
        return Ok(result);
    }
    let pages = lint::list_pages(project)?;
    let count = pages.len();
    let mut out = Vec::new();
    for page in pages.into_iter().skip(offset).take(limit) {
        let content = gate::read(project, &page)
            .map(|text| text.content)
            .unwrap_or_default();
        out.push(frontmatter::meta_for(&page, &content));
    }
    Ok((out, count))
}

pub(crate) fn read_wiki_only(project: &std::path::Path, rel: &str) -> Result<WikiText, String> {
    let rel = path::require_wiki_page(rel)?;
    gate::read(project, &rel)
}

#[tauri::command]
pub fn wiki_mcp_config() -> Result<mcp::McpSnippet, String> {
    if !crate::feature_mask::wiki_allowed() {
        return Err("forbidden".into());
    }
    mcp::snippet()
}

#[tauri::command]
pub async fn wiki_mcp_status() -> Result<mcp::McpStatus, String> {
    tauri::async_runtime::spawn_blocking(mcp::probe)
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn wiki_mcp_restart(
    app: AppHandle,
    mgr: tauri::State<'_, std::sync::Arc<crate::session_manager::SessionManager>>,
) -> Result<mcp::McpStatus, String> {
    let mut status = tauri::async_runtime::spawn_blocking(mcp::probe)
        .await
        .map_err(|err| err.to_string())?;
    if status.code == "ready" {
        status.live = mgr.apply_extensions_mcp_change(&app).await.to_string();
    }
    Ok(status)
}

#[tauri::command]
pub fn wiki_export_issue(
    issue_id: String,
    overwrite: Option<bool>,
) -> Result<export_issue::WikiExportResult, String> {
    export_issue::export_issue(&issue_id, overwrite.unwrap_or(false))
}

#[tauri::command]
pub fn wiki_fingerprint(project: String, path: String) -> Result<String, String> {
    gate::fingerprint(PathBuf::from(project).as_path(), &path)
}

#[tauri::command]
pub fn wiki_cache_get(project: String, key: String) -> Result<Option<String>, String> {
    gate::cache_get(PathBuf::from(project).as_path(), &key)
}

#[tauri::command]
pub fn wiki_cache_put(project: String, key: String, value: String) -> Result<(), String> {
    gate::cache_put(PathBuf::from(project).as_path(), &key, &value)
}

/// Headless completion. Does not append to a desktop session and does not
/// rewrite the agent `config.toml`.
#[tauri::command]
pub async fn wiki_ingest(
    app: AppHandle,
    project: String,
    source_path: String,
    model_id: Option<String>,
    force: Option<bool>,
) -> Result<ingest::IngestResult, String> {
    let force = force.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = ingest::try_acquire(&project)?;
        run_ingest_with_cli(&app, &project, &source_path, model_id, force)
    })
    .await
    .map_err(|_| "wiki_complete_join".to_string())?
}

pub(crate) fn run_ingest_with_cli(
    app: &AppHandle,
    project: &str,
    source_path: &str,
    model_id: Option<String>,
    force: bool,
) -> Result<ingest::IngestResult, String> {
    let app_complete = app.clone();
    let project_complete = project.to_string();
    let model_for_calls = model_id.clone();
    ingest::ingest_with_cli(app, project, source_path, force, move |prompt| {
        complete_prompt(
            app_complete.clone(),
            prompt.to_string(),
            project_complete.clone(),
            model_for_calls.clone(),
        )
        .map(|done| ingest::ModelReply {
            text: done.text,
            usage: done.usage,
            model_id: done.model_id,
        })
    })
}

pub(crate) fn sync_scheduled_sessions(
    project: &std::path::Path,
) -> Result<sessions::SessionSync, String> {
    sessions::sync_enabled_sources(project)
}

pub(crate) use ingest::{is_busy as ingest_busy, try_acquire as try_acquire_ingest};

#[tauri::command]
pub async fn wiki_complete(
    app: AppHandle,
    prompt: String,
    project: String,
    model_id: Option<String>,
) -> Result<WikiComplete, String> {
    tauri::async_runtime::spawn_blocking(move || complete_prompt(app, prompt, project, model_id))
        .await
        .map_err(|_| "wiki_complete_join".to_string())?
}

fn complete_prompt(
    app: AppHandle,
    prompt: String,
    project: String,
    model_id: Option<String>,
) -> Result<WikiComplete, String> {
    let settings = crate::store::load_settings();
    let workdir = path::require_project(PathBuf::from(&project).as_path())?;
    let (fallback, _) = complete::configured_model()?;
    let model = model_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .unwrap_or(fallback);
    let home = complete::home_for_wiki_model(&model, &settings.session_data_mode);
    let probe = crate::cli_probe::probe_cli(settings.manual_cli_path.as_deref());
    let cli = probe
        .path
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| "wiki_cli_missing".to_string())?;
    let parsed = complete::run(
        std::path::Path::new(&cli),
        &home,
        &model,
        &prompt,
        &workdir,
        complete::wiki_compile_timeout(settings.wiki_compile_timeout_min),
        clamp_wiki_compile_turns(settings.wiki_compile_max_turns),
        || {
            let _ = app.emit(complete::WIKI_CLI_STARTED_EVENT, &project);
        },
        |elapsed_ms| {
            let _ = app.emit(
                complete::WIKI_CLI_PULSE_EVENT,
                complete::WikiCliPulse {
                    project: project.clone(),
                    elapsed_ms,
                },
            );
        },
    )?;
    Ok(WikiComplete {
        text: parsed.text,
        model_id: model,
        usage: parsed.usage,
    })
}

#[tauri::command]
pub fn wiki_usage_list(project: String) -> Result<Vec<usage::WikiUsageEntry>, String> {
    usage::list(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_session_config_get(
    project: String,
) -> Result<session_config::SessionIngestConfig, String> {
    session_config::load_config(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_session_config_set(
    project: String,
    config: session_config::SessionIngestConfig,
) -> Result<session_config::SessionIngestConfig, String> {
    session_config::save_config(PathBuf::from(project).as_path(), config)
}

#[tauri::command]
pub fn wiki_prompts_get(project: String) -> Result<session_config::WikiPrompts, String> {
    session_config::load_prompts(PathBuf::from(project).as_path())
}

#[tauri::command]
pub fn wiki_prompts_set(
    project: String,
    prompts: session_config::WikiPrompts,
) -> Result<session_config::WikiPrompts, String> {
    session_config::save_prompts(PathBuf::from(project).as_path(), prompts)
}

#[tauri::command]
pub async fn wiki_sessions_scan(project: String) -> Result<Vec<sessions::SessionHit>, String> {
    tauri::async_runtime::spawn_blocking(move || sessions::scan(PathBuf::from(project).as_path()))
        .await
        .map_err(|_| "wiki_sessions_scan".to_string())?
}

#[tauri::command]
pub async fn wiki_sessions_sync(project: String) -> Result<sessions::SessionSync, String> {
    tauri::async_runtime::spawn_blocking(move || sessions::sync(PathBuf::from(project).as_path()))
        .await
        .map_err(|_| "wiki_sessions_sync".to_string())?
}

#[tauri::command]
pub fn wiki_usage_append(
    project: String,
    source: String,
    model_id: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    reported: Option<bool>,
) -> Result<Vec<usage::WikiUsageEntry>, String> {
    usage::append(
        PathBuf::from(project).as_path(),
        &source,
        model_id.as_deref().unwrap_or(""),
        input_tokens.unwrap_or(0),
        output_tokens.unwrap_or(0),
        total_tokens.unwrap_or(0),
        reported.unwrap_or(false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atlas-wiki-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rejects_escape_and_keeps_the_batch_unwritten() {
        let dir = scratch();
        let err = gate::write_pages(
            &dir,
            &[
                WikiPageInput {
                    path: "wiki/ok.md".into(),
                    content: "kept".into(),
                },
                WikiPageInput {
                    path: "wiki/../secret.md".into(),
                    content: "no".into(),
                },
            ],
            false,
        )
        .unwrap_err();
        assert_eq!(err, "wiki_path");
        assert!(!dir.join("wiki/ok.md").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn overwrite_is_refused_until_allowed() {
        let dir = scratch();
        gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/note.md".into(),
                content: "one".into(),
            }],
            false,
        )
        .unwrap();
        let err = gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/note.md".into(),
                content: "two".into(),
            }],
            false,
        )
        .unwrap_err();
        assert_eq!(err, "wiki_overwrite");
        assert_eq!(fs::read_to_string(dir.join("wiki/note.md")).unwrap(), "one");
        gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/note.md".into(),
                content: "two".into(),
            }],
            true,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(dir.join("wiki/note.md")).unwrap(), "two");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn lint_reports_a_broken_link_and_an_orphan() {
        let dir = scratch();
        gate::write_pages(
            &dir,
            &[
                WikiPageInput {
                    path: "wiki/index.md".into(),
                    content: "See [[alpha]] and [[missing]].".into(),
                },
                WikiPageInput {
                    path: "wiki/concepts/alpha.md".into(),
                    content: "# Alpha\n".into(),
                },
                WikiPageInput {
                    path: "wiki/concepts/alone.md".into(),
                    content: "# Alone\n".into(),
                },
            ],
            false,
        )
        .unwrap();
        let listed = lint::list_pages(&dir).unwrap();
        assert!(listed.iter().any(|p| p == "wiki/concepts/alone.md"));
        let report = lint::lint(&dir).unwrap();
        assert!(report.broken.iter().any(|b| b.target == "missing"));
        assert!(report.orphans.iter().any(|p| p.ends_with("alone.md")));
        assert!(!report.orphans.iter().any(|p| p.ends_with("alpha.md")));
        assert!(!report.orphans.iter().any(|p| p.ends_with("index.md")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_ranks_a_title_match() {
        let dir = scratch();
        gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/concepts/pump.md".into(),
                content: "# 水泵\n\nA pump moves water.\n".into(),
            }],
            false,
        )
        .unwrap();
        let hits = search::search(
            &dir,
            search::WikiQuery {
                text: "水泵",
                limit: 5,
                cwd: None,
                page_type: None,
                include_stale: false,
            },
        )
        .unwrap();
        assert_eq!(hits[0].path, "wiki/concepts/pump.md");
        assert!(hits[0].score >= 10);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_resolution_reads_settings_then_config_default() {
        assert_eq!(
            resolve_model_id(Some("grok-4.6"), "[models]\ndefault = \"other\"\n").unwrap(),
            "grok-4.6"
        );
        assert_eq!(
            resolve_model_id(None, "[models]\ndefault = \"atlas-main\"\n").unwrap(),
            "atlas-main"
        );
        assert_eq!(
            resolve_model_id(None, "").unwrap_err(),
            "wiki_model_missing"
        );
        let args = headless_args("atlas-main", "prompt.txt", 6);
        assert_eq!(clamp_wiki_compile_turns(0), 6);
        assert_eq!(clamp_wiki_compile_turns(4), 4);
        assert_eq!(clamp_wiki_compile_turns(99), 6);
        assert_eq!(clamp_wiki_compile_timeout_min(0), 15);
        assert_eq!(clamp_wiki_compile_timeout_min(15), 15);
        assert_eq!(clamp_wiki_compile_timeout_min(90), 15);
        assert!(args
            .windows(2)
            .any(|pair| pair[0] == "--prompt-file" && pair[1] == "prompt.txt"));
        assert!(!args.iter().any(|arg| arg == "-p"));
        assert!(args.iter().any(|a| a == "atlas-main"));
        assert!(args.iter().any(|a| a == "json"));
        assert!(args.windows(2).any(|pair| pair == ["--max-turns", "6"]));
        assert!(args.iter().any(|arg| arg == "--no-plan"));
        assert!(args.iter().any(|arg| arg.contains("read_file")));
        assert!(args.iter().any(|a| a == "--no-subagents"));
        assert!(!args.iter().any(|a| a == "--always-approve"));
        assert!(!args.iter().any(|a| a.contains("config.toml")));
    }

    #[test]
    fn raw_listing_skips_hidden_names() {
        let dir = scratch();
        fs::create_dir_all(dir.join("raw/sources")).unwrap();
        fs::write(dir.join("raw/sources/note.md"), "hello").unwrap();
        fs::write(dir.join("raw/.secret.md"), "no").unwrap();
        fs::create_dir_all(dir.join("wiki")).unwrap();
        fs::write(dir.join("wiki/index.md"), "index").unwrap();
        fs::create_dir_all(dir.join("raw/sessions/atlas")).unwrap();
        fs::write(dir.join("raw/sessions/atlas/parent.md"), "session").unwrap();
        fs::create_dir_all(dir.join("raw/sessions/projects")).unwrap();
        fs::write(dir.join("raw/sessions/projects/app.md"), "project").unwrap();
        let listed = lint::list_raw(&dir).unwrap();
        assert_eq!(
            listed,
            vec![
                "raw/sessions/projects/app.md".to_string(),
                "raw/sources/note.md".to_string(),
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_page_deletes_only_that_wiki_file() {
        let dir = scratch();
        gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/sources/note.md".into(),
                content: "Couldn't set model\n".into(),
            }],
            false,
        )
        .unwrap();
        gate::write_pages(
            &dir,
            &[WikiPageInput {
                path: "wiki/index.md".into(),
                content: "# Index\n".into(),
            }],
            false,
        )
        .unwrap();
        gate::remove_page(&dir, "wiki/sources/note.md").unwrap();
        let listed = lint::list_pages(&dir).unwrap();
        assert!(listed.iter().any(|p| p == "wiki/index.md"));
        assert!(!listed.iter().any(|p| p.ends_with("note.md")));
        assert!(gate::remove_page(&dir, "wiki/../secret.md").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_pages_stays_inside_wiki_markdown() {
        let dir = scratch();
        fs::create_dir_all(dir.join("wiki/concepts")).unwrap();
        fs::create_dir_all(dir.join("raw")).unwrap();
        fs::write(dir.join("wiki/concepts/pump.md"), "# 水泵\n").unwrap();
        fs::write(dir.join("raw/note.txt"), "secret").unwrap();
        let pages = gate::read_pages(
            &dir,
            &[
                "wiki/concepts/pump.md".into(),
                "wiki/missing.md".into(),
                "wiki/concepts/pump.md".into(),
            ],
        )
        .unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].path, "wiki/concepts/pump.md");
        assert!(pages[0].content.contains("水泵"));
        let err = gate::read_pages(&dir, &["raw/note.txt".into()]).unwrap_err();
        assert_eq!(err, "wiki_path");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compile_workdir_is_the_knowledge_base() {
        let dir = scratch();
        let resolved = path::require_project(&dir).unwrap();
        assert_eq!(resolved, dir.canonicalize().unwrap());
        assert!(path::require_project(std::path::Path::new("notes")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
