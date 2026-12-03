//! The routes of the agent that the server starts, and its terminal.
//!
//! Only the page drives the agent. An agent in a sandbox reaches the
//! server on a Unix socket, and must not start or type into an agent
//! outside its sandbox, so every route here refuses the socket.

use axum::Json;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use super::{ApiError, AppState, Via};
use crate::launch::{Launcher, Output, STOP_GRACE, StartError, Status};

fn page_only(via: Option<axum::Extension<Via>>) -> Result<(), ApiError> {
    match via {
        Some(_) => Err(ApiError {
            status: StatusCode::FORBIDDEN,
            code: "reader_only",
            message: "only the page drives the agent that qreview starts".to_owned(),
        }),
        None => Ok(()),
    }
}

pub(super) async fn status(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
) -> Result<Json<Status>, ApiError> {
    page_only(via)?;
    Ok(Json(state.launcher.status()))
}

pub(super) async fn start(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
) -> Result<Json<Status>, ApiError> {
    page_only(via)?;
    match state.launcher.start() {
        Ok(()) => Ok(Json(state.launcher.status())),
        Err(error @ StartError::NoCommand) => Err(ApiError::bad_request(format!(
            "{error}. Name the agent in the configuration of the user"
        ))),
        Err(error @ StartError::Running) => Err(ApiError {
            status: StatusCode::CONFLICT,
            code: "running",
            message: error.to_string(),
        }),
    }
}

pub(super) async fn stop(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
) -> Result<Json<Status>, ApiError> {
    page_only(via)?;
    state.launcher.stop(STOP_GRACE).await;
    Ok(Json(state.launcher.status()))
}

/// The terminal stream. A browser sends the cookie of the server with a
/// WebSocket that any page on `127.0.0.1` opens, whatever its port, so
/// the origin must be the server itself.
pub(super) async fn tty(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
    headers: HeaderMap,
    // Taken as a result, so the socket is refused before the upgrade is read.
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, ApiError> {
    page_only(via)?;
    same_origin(&headers)?;
    let upgrade = upgrade.map_err(|error| ApiError::bad_request(error.to_string()))?;
    let launcher = state.launcher.clone();
    Ok(upgrade.on_upgrade(move |socket| serve(launcher, socket)))
}

fn same_origin(headers: &HeaderMap) -> Result<(), ApiError> {
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
    match (text(header::ORIGIN), text(header::HOST)) {
        (Some(origin), Some(host)) if origin == format!("http://{host}") => Ok(()),
        _ => Err(ApiError {
            status: StatusCode::FORBIDDEN,
            code: "origin",
            message: "the terminal of the agent opens from the page of this server only".to_owned(),
        }),
    }
}

/// What the page sends as text: the size of its terminal.
#[derive(Deserialize)]
struct Control {
    resize: Option<Size>,
}

#[derive(Deserialize)]
struct Size {
    cols: u16,
    rows: u16,
}

/// The text frame that tells the page to clear its screen.
const RESET: &str = r#"{"reset":true}"#;

async fn serve(launcher: std::sync::Arc<Launcher>, mut socket: WebSocket) {
    let (kept, mut output) = launcher.attach();
    if socket.send(Message::Binary(kept.into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(keys))) => launcher.write(keys.to_vec()),
                Some(Ok(Message::Text(text))) => {
                    if let Ok(Control { resize: Some(size) }) = serde_json::from_str(&text) {
                        launcher.resize(size.cols, size.rows);
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            out = output.recv() => {
                let sent = match out {
                    Ok(Output::Data(bytes)) => socket.send(Message::Binary(bytes.into())).await,
                    Ok(Output::Reset) => socket.send(Message::Text(RESET.into())).await,
                    // A page too slow to follow draws the kept screen again.
                    Err(RecvError::Lagged(_)) => {
                        let (kept, again) = launcher.attach();
                        output = again;
                        match socket.send(Message::Text(RESET.into())).await {
                            Ok(()) => socket.send(Message::Binary(kept.into())).await,
                            error => error,
                        }
                    }
                    Err(RecvError::Closed) => break,
                };
                if sent.is_err() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(origin: Option<&str>, host: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        headers
    }

    #[test]
    fn the_terminal_opens_from_the_page_of_this_server_only() {
        assert!(same_origin(&headers(Some("http://127.0.0.1:4000"), "127.0.0.1:4000")).is_ok());
        // Another server on the loopback is the same site, and gets the cookie.
        assert!(same_origin(&headers(Some("http://127.0.0.1:8080"), "127.0.0.1:4000")).is_err());
        assert!(same_origin(&headers(None, "127.0.0.1:4000")).is_err());
    }
}
