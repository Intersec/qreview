//! Who may talk to the server.
//!
//! The server binds the loopback address, which stops another machine. It
//! does not stop another user on this one, or a page in another tab. A token
//! does.

use axum::extract::{Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::AppState;

/// The cookie the first page load leaves behind. The page names it after
/// the port: a browser scopes a cookie by host, not by port, so two servers
/// on the loopback would overwrite each other's cookie.
pub const COOKIE: &str = "qreview_token";

#[derive(Deserialize)]
pub struct TokenQuery {
    t: Option<String>,
}

/// A random token, made once per run.
pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system has no randomness");

    hex::encode(bytes)
}

/// Let the request through when it carries the token, as a query parameter
/// or as the cookie the first load set.
pub async fn guard(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
    request: Request,
    next: Next,
) -> Response {
    let from_query = query.t.as_deref() == Some(state.token.as_str());
    let from_cookie = has_cookie(&request, &state.token);

    if !from_query && !from_cookie {
        return (
            StatusCode::UNAUTHORIZED,
            "this page needs the token qreview printed",
        )
            .into_response();
    }

    let name = cookie_name(&request);
    let mut response = next.run(request).await;

    // Hand the cookie over once, so the address bar stays clean afterwards.
    if from_query && !from_cookie {
        let value = format!(
            "{}={}; Path=/; SameSite=Strict; HttpOnly",
            name, state.token
        );
        if let Ok(value) = value.parse() {
            response.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
    response
}

/// The name of the cookie for the port the browser asked.
fn cookie_name(request: &Request) -> String {
    let port = request
        .headers()
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.rsplit_once(':'))
        .map(|(_, port)| port)
        .filter(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));

    match port {
        Some(port) => format!("{COOKIE}_{port}"),
        None => COOKIE.to_owned(),
    }
}

/// True when one of our cookies holds the token. The value decides, not the
/// name: the browser also sends the cookies of the other servers on the
/// loopback, and the agent sends the bare name.
fn has_cookie(request: &Request, token: &str) -> bool {
    request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .any(|(name, value)| name.starts_with(COOKIE) && value == token)
}
