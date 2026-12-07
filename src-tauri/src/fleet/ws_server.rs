//! Inbound WebSocket for remote `atlas agent --grok-ws-url` workers.
//!
//! One text frame is one ACP line. Identity is `agent_id` and `token` on `/ws`.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Query};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

use super::protocol::{remote_agent_id, token_matches, LineEvent};
use super::{can_take_worker, hub_token};

const PING_EVERY: Duration = Duration::from_secs(15);

pub async fn serve(listener: TcpListener, shutdown: oneshot::Receiver<()>) {
    let app = Router::new().route("/ws", get(ws_route));
    // ConnectInfo is only inserted by this adapter. Passing the router
    // straight to axum::serve answers every upgrade with HTTP 500, and the
    // CLI reports a failed WebSocket handshake.
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        let _ = shutdown.await;
    })
    .await;
    if let Err(err) = result {
        tracing::warn!(target: "fleet", "listener stopped: {err}");
    }
}

fn peer_ip(addr: SocketAddr) -> String {
    match addr.ip() {
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map(|v4| v4.to_string())
            .unwrap_or_else(|| ip.to_string()),
        IpAddr::V4(ip) => ip.to_string(),
    }
}

async fn ws_route(
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Query(q): Query<HashMap<String, String>>,
    upgrade: WebSocketUpgrade,
) -> impl IntoResponse {
    let agent_raw = q.get("agent_id").map(|s| s.as_str()).unwrap_or("");
    let token = q.get("token").cloned().unwrap_or_default();
    if !token_matches(&hub_token(), &token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(agent_id) = remote_agent_id(agent_raw) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !can_take_worker(&agent_id) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let address = peer_ip(addr);
    upgrade
        .on_upgrade(move |socket| super::accept_worker(agent_id, address, socket))
        .into_response()
}

pub async fn pump(
    socket: WebSocket,
    mut out_rx: mpsc::UnboundedReceiver<String>,
    line_tx: mpsc::UnboundedSender<LineEvent>,
    stop: Arc<AtomicBool>,
) {
    let (mut sink, mut stream) = socket.split();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        tokio::select! {
            _ = ping.tick() => {
                // A quiet worker is still online. Only a failed write or a
                // closed read ends the socket; missing business traffic does not.
                if sink.send(Message::Ping(vec![1].into())).await.is_err() {
                    break;
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if forward_frame(&line_tx, text.as_str()).is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        if let Ok(text) = std::str::from_utf8(&bytes) {
                            if forward_frame(&line_tx, text).is_err() {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if sink.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                }
            }
            outgoing = out_rx.recv() => {
                match outgoing {
                    Some(line) => {
                        if sink.send(Message::Text(line.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }
    let _ = line_tx.send(LineEvent::Closed);
    let _ = sink.close().await;
}

fn forward_frame(line_tx: &mpsc::UnboundedSender<LineEvent>, text: &str) -> Result<(), ()> {
    for piece in text.split(['\n', '\r']) {
        if let Some(line) = super::protocol::inbound_frame_to_line(piece) {
            if line_tx.send(LineEvent::Line(line)).is_err() {
                return Err(());
            }
        }
    }
    Ok(())
}
