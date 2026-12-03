//! The version that the page shows, for the agent.
//!
//! The worktree of the agent is not the series under review, so `HEAD`
//! tells it nothing about what the reader reads. See section 5.5 of the
//! design.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{ApiError, AppState, Via};

/// What the page names at each move of the reader.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub key: String,
    /// The commit of the version on the screen.
    pub commit: String,
    /// The commit it is compared with. None for the auto-merge of a merge,
    /// which is no commit.
    #[serde(default)]
    pub base: Option<String>,
    /// The patch set on the screen, when the change has several.
    #[serde(default)]
    pub patch_set: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Target {
    /// The version that the page shows, with the subject of its change.
    /// None before a page opens a change.
    reading: Option<Reading>,
    series: Vec<Change>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reading {
    #[serde(flatten)]
    view: View,
    subject: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Change {
    key: String,
    change_id: Option<String>,
    subject: String,
    commit: String,
}

pub(super) async fn get(State(state): State<AppState>) -> Json<Target> {
    let view = state.view.lock().unwrap().clone();
    let session = state.session.read().await;
    let changes = &session.series.changes;

    let reading = view.map(|view| Reading {
        subject: changes
            .iter()
            .find(|change| change.key == view.key)
            .map(|change| change.subject.clone())
            .unwrap_or_default(),
        view,
    });
    let series = changes
        .iter()
        .map(|change| Change {
            key: change.key.clone(),
            change_id: change.change_id.clone(),
            subject: change.subject.clone(),
            commit: change.commit.clone(),
        })
        .collect();
    Json(Target { reading, series })
}

/// Only the page says what the reader reads.
pub(super) async fn put(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
    Json(view): Json<View>,
) -> Result<StatusCode, ApiError> {
    if via.is_some() {
        return Err(ApiError {
            status: StatusCode::FORBIDDEN,
            code: "reader_only",
            message: "only the page says which version the reader reads".to_owned(),
        });
    }
    if view.key.is_empty() || view.commit.is_empty() {
        return Err(ApiError::bad_request(
            "a view names a change and a commit".to_owned(),
        ));
    }
    *state.view.lock().unwrap() = Some(view);
    Ok(StatusCode::NO_CONTENT)
}
