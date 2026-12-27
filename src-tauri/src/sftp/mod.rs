//! Per-PTY SFTP sessions. Only trusted desktop IPC can open the subsystem,
//! select local paths, authorize directories or consume a proposal.
mod transfer;
mod transport;
use super::*;
use russh_sftp::client::SftpSession;
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};

fn err<E>(_: E) -> String {
    "SFTP_IO".into()
}
type ResultV = Result<Value, String>;

pub(super) struct Connection(Arc<Link>);
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.detached.store(true, Ordering::Release);
        self.0.cancel.store(true, Ordering::Release);
        self.0.closed.notify_one();
        self.0.state.lock().auth = None;
    }
}
#[derive(Default)]
struct Link {
    id: String,
    transport: OnceLock<transport::Transport>,
    state: Mutex<Panel>,
    closed: tokio::sync::Notify,
    cancel: AtomicBool,
    detached: AtomicBool,
    busy: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Panel {
    auth: Option<(String, String, tokio::sync::oneshot::Sender<String>)>,
    heartbeat: Option<Instant>,
    grants: Vec<Share>,
    pending: Vec<Proposal>,
    results: Vec<Value>,
    progress: Option<Value>,
    running: Option<String>,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Share {
    asset: String,
    share_id: String,
    dir: String,
    mode: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Proposal {
    job_id: String,
    share_id: String,
    auto: bool,
    #[serde(flatten)]
    op: Op,
    #[serde(skip)]
    created: Instant,
}

#[derive(Deserialize, Serialize, Clone, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Op {
    action: String,
    dir: String,
    name: String,
    new_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RemoteRequest {
    pub action: String,
    #[serde(default)]
    share_id: String,
    #[serde(default)]
    job_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    new_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UiRequest {
    sid: String,
    chat: String,
    action: String,
    link_id: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    local: String,
    #[serde(default)]
    op: Op,
    #[serde(default)]
    overwrite: bool,
}

impl Panel {
    fn finish(&mut self, id: &str, result: &ResultV) {
        if self.results.len() >= 32 {
            self.results.remove(0);
        }
        self.results.push(match result {
            Ok(data) => json!({"jobId":id,"status":"done","data":data}),
            Err(e) => json!({"jobId":id,"status":"failed","error":e}),
        });
    }
    fn expire(&mut self) {
        if self
            .heartbeat
            .is_none_or(|v| v.elapsed() > Duration::from_secs(8))
        {
            self.pending.clear();
            self.grants.clear();
        }
        while self
            .pending
            .first()
            .is_some_and(|p| p.created.elapsed() > Duration::from_secs(120))
        {
            let p = self.pending.remove(0);
            self.finish(&p.job_id, &Err("EXPIRED".into()));
            self.results.last_mut().unwrap()["shareId"] = json!(p.share_id);
        }
    }
    // A single approval can cover the visible prefix of equal uploads on
    // distinct relaxed shares. Never combine a strict or different request.
    fn batch(&self) -> Vec<&Proposal> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for p in &self.pending {
            if p.op.action != "upload"
                || p.op.name != self.pending[0].op.name
                || !seen.insert(&p.share_id)
                || !self
                    .grants
                    .iter()
                    .any(|g| g.share_id == p.share_id && g.mode == "relaxed")
            {
                break;
            }
            out.push(p);
        }
        out
    }
    fn propose(&mut self, req: RemoteRequest) -> ResultV {
        let g = self
            .grants
            .iter()
            .find(|g| g.share_id == req.share_id)
            .ok_or("NOT_BOUND")?;
        let action = req.action.strip_prefix("sftp_").ok_or("INVALID_ACTION")?;
        let read = matches!(action, "list" | "stat");
        if !(read
            || matches!(
                action,
                "upload" | "download" | "mkdir" | "rename" | "delete"
            ))
            || (!read && g.mode == "read")
            || self.pending.len() >= 8
            || (action != "list" && !transfer::leaf(&req.name))
            || (action == "rename" && !transfer::leaf(&req.new_name))
            || (action == "list" && !req.name.is_empty())
            || !req.job_id.is_empty()
            || (action != "rename" && !req.new_name.is_empty())
        {
            return Err("DENIED".into());
        }
        let p = Proposal {
            job_id: uuid(),
            share_id: g.share_id.clone(),
            auto: read && g.mode != "confirm",
            created: Instant::now(),
            op: Op {
                action: action.into(),
                dir: g.dir.clone(),
                name: req.name,
                new_name: req.new_name,
            },
        };
        let reply = json!({"jobId":p.job_id,"status":"pending","dir":g.dir});
        self.pending.push(p);
        Ok(reply)
    }
    fn take(&mut self, id: &str, automatic: bool) -> Result<Op, String> {
        self.expire();
        let p = self
            .pending
            .first()
            .filter(|p| p.job_id == id && p.auto == automatic)
            .ok_or("STALE")?;
        if !self
            .grants
            .iter()
            .any(|g| g.share_id == p.share_id && g.dir == p.op.dir)
        {
            return Err("NOT_BOUND".into());
        }
        Ok(self.pending.remove(0).op)
    }
}

pub(super) fn request(token: &str, ctx: &Context, req: RemoteRequest) -> ResultV {
    let state = STATE.lock();
    let (chat, _) = state
        .clients
        .iter()
        .find(|(_, (_, key))| key == token)
        .ok_or("NOT_BOUND")?;
    if !state.valid(chat, ctx) {
        return Err("NOT_BOUND".into());
    }
    let mut shares = vec![];
    for t in state.terminals.values().filter(|t| &t.chat == chat) {
        let Some(Connection(link)) = &t.files else {
            continue;
        };
        let mut p = link.state.lock();
        p.expire();
        if req.action == "sftp_sessions" {
            shares.extend(p.grants.clone());
            continue;
        }
        if !p.grants.iter().any(|g| g.share_id == req.share_id) {
            continue;
        }
        if matches!(req.action.as_str(), "sftp_transfer_status" | "sftp_cancel") {
            if let Some(item) = p
                .results
                .iter()
                .find(|v| v["jobId"] == req.job_id && v["shareId"] == req.share_id)
            {
                return Ok(item.clone());
            }
            if let Some(idx) = p
                .pending
                .iter()
                .position(|v| v.job_id == req.job_id && v.share_id == req.share_id)
            {
                if req.action == "sftp_cancel" {
                    p.pending.remove(idx);
                    p.finish(&req.job_id, &Err("CANCELLED".into()));
                    p.results.last_mut().unwrap()["shareId"] = json!(req.share_id);
                    return Ok(json!({"status":"cancelled"}));
                }
                return Ok(json!({"status":"pending"}));
            }
            if p.running.as_deref() == Some(&req.job_id)
                && p.progress
                    .as_ref()
                    .is_some_and(|v| v["shareId"] == req.share_id)
            {
                if req.action == "sftp_cancel" {
                    link.cancel.store(true, Ordering::Release);
                }
                return Ok(
                    json!({"status":"running","bytes":p.progress.as_ref().unwrap()["bytes"]}),
                );
            }
            return Err("STALE".into());
        }
        return p.propose(req);
    }
    if req.action == "sftp_sessions" {
        Ok(json!({"shares":shares}))
    } else {
        Err("NOT_BOUND".into())
    }
}

fn get_link(
    owner: &str,
    r: &UiRequest,
    ctx: &Context,
) -> Result<(Arc<Link>, Option<JumpProfile>, bool), String> {
    let mut st = STATE.lock();
    let valid = st.valid(&r.chat, ctx);
    let t = st.owner(&r.sid, owner)?;
    if t.chat != r.chat || r.link_id.is_empty() {
        return Err("NOT_BOUND".into());
    }
    if r.action == "open" {
        let profile = t.profile.clone().ok_or("NOT_BOUND")?;
        let link = Arc::new(Link {
            id: r.link_id.clone(),
            ..Link::default()
        });
        t.files = Some(Connection(link.clone()));
        return Ok((link, Some(profile), valid));
    }
    let link = t
        .files
        .as_ref()
        .filter(|v| v.0.id == r.link_id)
        .ok_or("NOT_BOUND")?
        .0
        .clone();
    if r.action == "close" {
        t.files = None;
    }
    Ok((link, None, valid))
}

pub async fn control(app: &AppHandle, owner: &str, r: UiRequest) -> ResultV {
    let (link, profile, valid) = get_link(owner, &r, &context(app))?;
    if let Some(profile) = profile {
        let result = transport::connect(&profile, &link).await;
        link.state.lock().auth = None;
        let transport = result.map_err(|_| "SFTP_CONNECT")?;
        let dir = transport.client.canonicalize(".").await.map_err(err)?;
        link.transport.set(transport).map_err(|_| "STALE")?;
        return Ok(json!({"dir":dir}));
    }
    {
        let mut p = link.state.lock();
        p.expire();
        if !valid {
            if p.running.is_some() {
                link.cancel.store(true, Ordering::Release);
            }
            p.grants.clear();
            p.pending.clear();
        }
        match r.action.as_str() {
            "close" => return Ok(Value::Null),
            "poll" => {
                p.heartbeat = Some(Instant::now());
                let auth = p
                    .auth
                    .as_ref()
                    .map(|(id, text, _)| json!({"id":id,"text":text}));
                return Ok(
                    json!({"auth":auth,"progress":p.progress,"shares":p.grants,"pending":p.pending.first(),"batch":p.batch(),"eligible":valid}),
                );
            }
            "answer" => {
                if !p.auth.as_ref().is_some_and(|(id, _, _)| id == &r.id)
                    || r.value.len() > 4096
                    || r.value.contains(['\r', '\n', '\0'])
                {
                    return Err("STALE".into());
                }
                p.auth.take().unwrap().2.send(r.value).map_err(err)?;
                return Ok(Value::Null);
            }
            "cancel" => {
                link.cancel.store(true, Ordering::Release);
                return Ok(Value::Null);
            }
            "revoke" => {
                p.pending.clear();
                p.grants.clear();
                p.results.clear();
                if p.running.is_some() {
                    link.cancel.store(true, Ordering::Release);
                }
                return Ok(Value::Null);
            }
            "reject" => {
                let i = p
                    .pending
                    .iter()
                    .position(|v| v.job_id == r.id)
                    .ok_or("STALE")?;
                let item = p.pending.remove(i);
                p.finish(&r.id, &Err("REJECTED".into()));
                p.results.last_mut().unwrap()["shareId"] = json!(item.share_id);
                return Ok(Value::Null);
            }
            _ => {}
        }
    }
    if r.action == "local" {
        return transfer::local(&r.local).await;
    }
    if r.action == "folder" {
        return tauri::async_runtime::spawn_blocking(|| {
            Ok(json!(rfd::FileDialog::new().pick_folder()))
        })
        .await
        .map_err(err)?;
    }
    let _guard = link.busy.try_lock().map_err(|_| "BUSY")?;
    let client = &link.transport.get().ok_or("SFTP_CONNECT")?.client;
    if r.action == "share" {
        if !valid || !matches!(r.value.as_str(), "confirm" | "read" | "relaxed") {
            return Err("NOT_BOUND".into());
        }
        let asset = r.op.name.trim();
        if asset.is_empty() || asset.len() > 128 || asset.chars().any(char::is_control) {
            return Err("INVALID_ASSET".into());
        }
        let dir = transfer::directory(client, &r.op.dir).await?;
        if dir != r.op.dir {
            return Err("CHANGED".into());
        }
        let mut p = link.state.lock();
        if p.grants.len() >= 8 || p.grants.iter().any(|g| g.dir == dir) {
            return Err("DENIED".into());
        }
        p.grants.push(Share {
            asset: asset.into(),
            share_id: uuid(),
            dir,
            mode: r.value,
        });
        p.heartbeat = Some(Instant::now());
        return Ok(Value::Null);
    }
    let ai = matches!(r.action.as_str(), "approve" | "auto");
    let (op, share) = {
        let mut p = link.state.lock();
        let (op, share) = if ai && valid {
            let share = p.pending.first().ok_or("STALE")?.share_id.clone();
            let op = p.take(&r.id, r.action == "auto")?;
            p.running = Some(r.id.clone());
            (op, share)
        } else if r.action == "run" {
            (r.op, String::new())
        } else {
            return Err("NOT_BOUND".into());
        };
        link.cancel.store(false, Ordering::Release);
        if link.detached.load(Ordering::Acquire) {
            return Err("STALE".into());
        }
        p.progress = Some(json!({"bytes":0,"total":0,"shareId":share}));
        (op, share)
    };
    let result = transfer::run(client, &link, &op, &r.local, r.overwrite, ai).await;
    let mut p = link.state.lock();
    p.progress = None;
    if ai {
        p.running = None;
        p.finish(&r.id, &result);
        p.results.last_mut().unwrap()["shareId"] = json!(share);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup(mode: &str) -> Panel {
        Panel {
            heartbeat: Some(Instant::now()),
            grants: vec![Share {
                asset: "demo".into(),
                share_id: "shared".into(),
                dir: "/approved".into(),
                mode: mode.into(),
            }],
            ..Panel::default()
        }
    }
    fn req(action: &str, name: &str) -> RemoteRequest {
        RemoteRequest {
            action: format!("sftp_{action}"),
            share_id: "shared".into(),
            name: name.into(),
            new_name: String::new(),
            job_id: String::new(),
        }
    }
    #[test]
    fn proposal_ids_are_one_use_scoped_and_never_auto_write() {
        for mode in ["confirm", "relaxed", "read"] {
            let mut p = setup(mode);
            let id = p.propose(req("list", "")).unwrap()["jobId"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(p.take("other", true).is_err());
            assert!(p.take(&id, mode == "confirm").is_err());
            assert_eq!(p.take(&id, mode != "confirm").unwrap().dir, "/approved");
            assert!(p.take(&id, true).is_err());
            assert!(p.propose(req("upload", "../hidden")).is_err());
            for action in ["upload", "delete", "mkdir", "download"] {
                let r = p.propose(req(action, "payload"));
                if mode == "read" {
                    assert!(r.is_err());
                    continue;
                }
                let id = r.unwrap()["jobId"].as_str().unwrap().to_string();
                assert!(p.take(&id, true).is_err());
                assert_eq!(p.take(&id, false).unwrap().name, "payload");
            }
        }
    }
    #[test]
    fn expires_and_cannot_supply_local_paths_or_approval() {
        let mut p = setup("relaxed");
        p.propose(req("upload", "name")).unwrap();
        p.heartbeat = Some(Instant::now() - Duration::from_secs(10));
        p.expire();
        assert!(p.grants.is_empty() && p.pending.is_empty());
        for key in [
            "local",
            "dir",
            "overwrite",
            "approve",
            "password",
            "profile",
        ] {
            let mut v = json!({"action":"sftp_upload","name":"a","shareId":"x"});
            v[key] = json!("anything");
            assert!(serde_json::from_value::<RemoteRequest>(v).is_err());
        }
    }
}

#[cfg(test)]
#[test]
fn combined_review_never_includes_strict_or_duplicate_targets() {
    let mut p = Panel::default();
    for (id, mode) in [("a", "relaxed"), ("b", "relaxed"), ("c", "confirm")] {
        p.grants.push(Share {
            asset: id.into(),
            share_id: id.into(),
            mode: mode.into(),
            dir: format!("/{id}"),
        });
        p.propose(RemoteRequest {
            action: "sftp_upload".into(),
            share_id: id.into(),
            name: "file".into(),
            new_name: String::new(),
            job_id: String::new(),
        })
        .unwrap();
    }
    assert_eq!(p.batch().len(), 2);
    p.pending[1].share_id = "a".into();
    assert_eq!(p.batch().len(), 1);
}
