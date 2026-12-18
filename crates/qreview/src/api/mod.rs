//! The HTTP routes.
//!
//! Every answer is JSON, and every error carries the same shape, so the
//! interface never has to guess what came back.

pub mod auth;
mod pane;
mod view;

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::anchor::{self, Placed};
use crate::comments::{EditComment, NewComment};
use crate::events::{Batch, Events, Kind};
use crate::git::merge::Base;
use crate::model::{ChangeSummary, FileDiff, FileEntry, Preview, Series};
use crate::patchset::PatchSet;
use crate::session::Against;
use crate::session::Session;
use crate::session::{Drawable, Rendering};
use crate::store::model::{Author, ChangeFile, Comment, Side};

#[derive(Clone)]
pub struct AppState {
    pub session: Arc<RwLock<Session>>,
    pub token: Arc<String>,
    /// The three layers, folded. The panel writes it and every route reads
    /// it, so a setting takes effect on the next request.
    pub config: Arc<std::sync::RwLock<crate::config::Config>>,
    /// Where the repository layer lives, so a write can read it back.
    pub root: Arc<std::path::PathBuf>,
    /// Whether a newer qreview is out. Asked once, by whoever asks first.
    release: Arc<tokio::sync::OnceCell<crate::update::Release>>,
    /// What the server has in hand. The task that reads ahead waits for a
    /// quiet moment, so it never competes with the reader.
    busy: Arc<std::sync::Mutex<Busy>>,
    /// The writes to the store, for the party that did not make them.
    pub events: Arc<Events>,
    /// Where the themes of the user are read again at each page load. None
    /// reads nothing, which is what a test that sets no directory wants.
    themes: Option<Arc<std::path::PathBuf>>,
    /// What the terminal must say about the themes read again.
    pub notes: Arc<crate::status::Notes>,
    /// The agent that the page can start, in a terminal pane.
    pub launcher: Arc<crate::launch::Launcher>,
    /// The version that a page shows, the newest one named. In memory only.
    view: Arc<std::sync::Mutex<Option<view::View>>>,
}

/// What the server is doing, as the read-ahead task needs to know it.
#[derive(Debug)]
struct Busy {
    /// Requests being answered right now.
    in_hand: usize,
    /// When the last one ended.
    ended: std::time::Instant,
}

impl AppState {
    pub fn new(session: Session, token: String) -> Self {
        Self {
            session: Arc::new(RwLock::new(session)),
            token: Arc::new(token),
            config: Arc::new(std::sync::RwLock::new(crate::config::Config::default())),
            root: Arc::new(std::path::PathBuf::from(".")),
            release: Arc::new(tokio::sync::OnceCell::new()),
            busy: Arc::new(std::sync::Mutex::new(Busy {
                in_hand: 0,
                ended: std::time::Instant::now(),
            })),
            events: Arc::new(Events::default()),
            themes: None,
            notes: Arc::new(crate::status::Notes::default()),
            launcher: crate::launch::Launcher::new(None, [], std::path::PathBuf::from(".")),
            view: Arc::default(),
        }
    }

    /// The agent that the page starts. Its state reaches the waits of the
    /// pages, so the pane and the top bar follow it.
    pub fn with_launcher(mut self, launcher: Arc<crate::launch::Launcher>) -> Self {
        let mut status = launcher.watch();
        let events = self.events.clone();
        tokio::spawn(async move {
            loop {
                let state = status.borrow_and_update().state;
                events.set_process(state);
                if status.changed().await.is_err() {
                    break;
                }
            }
        });
        self.launcher = launcher;
        self
    }

    /// The configuration this run started with, and where it came from.
    pub fn with_config(mut self, config: crate::config::Config, root: std::path::PathBuf) -> Self {
        self.notes = Arc::new(crate::status::Notes::said(&config.notes));
        self.config = Arc::new(std::sync::RwLock::new(config));
        self.root = Arc::new(root);
        self
    }

    /// Read the themes of the user again at each page load, from `dir`.
    pub fn with_themes(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.themes = dir.map(Arc::new);
        self
    }

    /// Read the theme files again, so an edited theme shows on a reload
    /// with no restart. The rest of the configuration is read at startup.
    async fn reload_themes(&self) {
        let Some(dir) = self.themes.clone() else {
            return;
        };
        // Read the files before the lock, so no reader of the configuration
        // waits on the disk. The directory holds any number of files, so
        // the read runs off the workers that answer the other requests.
        let read = dir.clone();
        let Ok(loaded) = tokio::task::spawn_blocking(move || crate::theme::load_dir(&read)).await
        else {
            // The themes of the last load stay: a theme never stops the tool.
            return;
        };
        let mut config = self
            .config
            .write()
            .expect("the configuration lock is poisoned");
        config.use_themes(&dir, loaded);
        self.notes.offer(&config.notes);
    }

    /// How long the server has had nothing in hand.
    ///
    /// Zero while a request is being answered, however long it runs. A
    /// timestamp alone would not do: the middle of a request that takes a
    /// second and a half reads as a quiet second.
    fn quiet_for(&self) -> std::time::Duration {
        let busy = self.busy.lock().unwrap();

        match busy.in_hand {
            0 => busy.ended.elapsed(),
            _ => std::time::Duration::ZERO,
        }
    }

    fn config(&self) -> crate::config::Config {
        self.config
            .read()
            .expect("the configuration lock is poisoned")
            .clone()
    }
}

/// The whole application: the routes, the interface, and the token guard.
///
/// The interface is inside the guard, not beside it. The first page load is
/// what carries the token and takes the cookie back, so a page served
/// outside the guard would never get one, and every API call would fail.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/api/session", get(session))
        .route("/api/session/refresh", post(refresh))
        .route("/api/series/extend", post(extend))
        .route("/api/series/fix", post(fix_series))
        .route("/api/changes/{key}", get(change).patch(mark_change))
        .route("/api/changes/{key}/files", get(files))
        .route("/api/changes/{key}/diff", get(diff))
        .route("/api/changes/{key}/blame", get(blame))
        .route("/api/gerrit/commits", post(gerrit_commits))
        .route("/api/gerrit/status", get(gerrit_status))
        .route("/api/activity", get(activity))
        .route("/api/trace", get(trace_lines))
        .route("/api/gerrit/threads", get(gerrit_threads))
        .route("/api/changes/{key}/gerrit/send", post(send_drafts))
        .route("/api/series/gerrit/send", post(send_series_drafts))
        .route("/api/changes/{key}/gerrit/outbox", get(outbox))
        .route("/api/changes/{key}/gerrit/sent", post(agent_sent))
        .route("/api/changes/{key}/gerrit/feed", post(feed))
        .route("/api/changes/{key}/mergelist", get(mergelist))
        .route("/api/comments", get(all_comments))
        .route("/api/events", get(events))
        .route("/api/migrate", post(migrate))
        .route("/api/map", post(map_places))
        .route("/api/changes/{key}/fix", post(fix))
        .route("/api/changes/{key}/clean", post(clean))
        .route("/api/update", get(update))
        .route("/api/export", get(export))
        .route("/api/config", get(config).put(save_config))
        .route("/api/view", get(view::get).put(view::put))
        .route("/api/agent", get(pane::status))
        .route("/api/agent/start", post(pane::start))
        .route("/api/agent/stop", post(pane::stop))
        .route("/api/agent/tty", get(pane::tty))
        .route("/api/changes/{key}/lines", get(lines))
        .route("/api/changes/{key}/rendered", get(rendered))
        .route("/api/changes/{key}/blob", get(blob))
        .route("/api/changes/{key}/patchsets", get(patchsets))
        .route("/api/changes/{key}/posted", get(posted))
        .route(
            "/api/changes/{key}/patchsets/{number}/fetch",
            post(fetch_patch_set),
        )
        .route(
            "/api/changes/{key}/comments",
            get(comments).post(add_comment),
        )
        .route(
            "/api/changes/{key}/comments/{id}",
            axum::routing::patch(edit_comment).delete(delete_comment),
        )
        .route("/api/changes/{key}/comments/{id}/ask", post(ask))
        .fallback(interface)
        .layer(middleware::from_fn_with_state(state.clone(), auth::guard))
        .layer(middleware::from_fn_with_state(state.clone(), timed))
        .with_state(state)
}

/// The way a request came in. The router of the Unix socket carries
/// `Via::Socket`; the port carries nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Socket,
}

/// The router of the Unix socket: the same routes, marked, so a route that
/// only the page may call can refuse the agent.
pub fn on_socket(app: Router) -> Router {
    app.layer(axum::Extension(Via::Socket))
}

/// Time the whole request, so a trace shows what the browser waited for.
///
/// It sits outside the token guard: a request that fails the guard is worth
/// a line too.
async fn timed(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    // The Trace window and the status of the page ask every second: a line
    // for each would bury the work they show.
    let path = request.uri().path();
    let watching = path == "/api/trace" || path == "/api/activity";
    let started = crate::trace::start().filter(|_| !watching);
    let what = started.map(|_| format!("{} {}", request.method(), without_token(request.uri())));

    // A wait on the events is held for half a minute and does no work. It
    // must not keep the read-ahead from its quiet moment, nor does a look
    // at the trace.
    let waits = path == "/api/events" || watching;
    let _in_hand = (!waits).then(|| InHand::new(state));
    let response = next.run(request).await;

    crate::trace::since(started, || {
        format!(
            "{} -> {}",
            what.unwrap_or_default(),
            response.status().as_u16()
        )
    });
    response
}

/// Held while one request is being answered.
///
/// A guard rather than a pair of calls: the browser can hang up, and then
/// the answer is dropped half made. A count that never came back down would
/// leave the server looking busy for the rest of the run.
struct InHand(AppState);

impl InHand {
    fn new(state: AppState) -> Self {
        state.busy.lock().unwrap().in_hand += 1;

        Self(state)
    }
}

impl Drop for InHand {
    fn drop(&mut self) {
        let mut busy = self.0.busy.lock().unwrap();
        busy.in_hand = busy.in_hand.saturating_sub(1);
        busy.ended = std::time::Instant::now();
    }
}

/// The address a trace may print. The token never belongs in a log.
fn without_token(uri: &axum::http::Uri) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_owned();
    };

    let kept: Vec<&str> = query.split('&').filter(|p| !p.starts_with("t=")).collect();
    match kept.is_empty() {
        true => path.to_owned(),
        false => format!("{path}?{}", kept.join("&")),
    }
}

/// How long the server must have been quiet before the task reads on.
const QUIET: std::time::Duration = std::time::Duration::from_millis(750);

/// Read the file list of every change of the series, before it is asked for.
///
/// A change of many files costs about a second of rename and copy detection,
/// and the reader pays it on the click that opens the change. A reader opens
/// one change and reads it for a while, so the rest is read in that time.
///
/// **Only while nobody is waiting.** The task holds before every change until
/// the server has answered nothing for `QUIET`. Read ahead of a reader who is
/// still clicking, it would take the git and the processor that the click
/// needs, and make the change they asked for slower to buy one they may never
/// open.
///
/// The newest change is left out: the page opens on it, and that request is
/// already in flight.
///
/// The session is held only while the base of a change is resolved. The long
/// call runs outside it, so a request the reader made is never behind this
/// one.
pub fn read_ahead(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let how = how(&state, None);
        let (git, lists, keys) = {
            let session = state.session.read().await;
            (
                session.git.clone(),
                session.lists.clone(),
                session
                    .series
                    .changes
                    .iter()
                    .skip(1)
                    .map(|change| change.key.clone())
                    .collect::<Vec<_>>(),
            )
        };

        for key in keys {
            quiet(&state).await;

            let pair = {
                let session = state.session.read().await;

                match session.commit_of(&key) {
                    Some(rev) => session
                        .base_of(&rev, &Against::Parent)
                        .await
                        .ok()
                        .map(|base| (base, rev)),
                    None => None,
                }
            };

            let Some((base, rev)) = pair else {
                continue;
            };
            if let Err(error) = lists.of(&git, &base, &rev, &how).await {
                // Nobody asked for this yet. The read that does will say so.
                crate::trace::note(|| format!("read ahead of {rev} failed: {error}"));
            }
        }
    })
}

/// Hold until the server has answered nothing for `QUIET`.
async fn quiet(state: &AppState) {
    while let Some(left) = QUIET
        .checked_sub(state.quiet_for())
        .filter(|l| !l.is_zero())
    {
        tokio::time::sleep(left).await;
    }
}

/// The interface, out of the binary.
async fn interface(uri: axum::http::Uri) -> Response {
    match crate::assets::get(uri.path()) {
        Some((body, mime)) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, mime)],
            axum::body::Body::from(body),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "the interface is not built").into_response(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionBody {
    version: &'static str,
    /// The release and the commit under it, for the tooltip.
    build: &'static str,
    series: Series,
    config: crate::config::Config,
}

async fn session(State(state): State<AppState>) -> Json<SessionBody> {
    // The working tree moves while the page is open. The reload is where the
    // series catches up with it. The themes are read before the session
    // lock, which every other request waits on.
    state.reload_themes().await;
    let mut session = state.session.write().await;
    session.refresh_worktree().await;

    Json(body(&session, &state))
}

/// Read the repository again, and answer with the series it holds now.
///
/// `GET /api/session` catches up with the working tree alone, because a page
/// load must not walk the history a second time. Here the reader asked for
/// it, so the whole series is resolved again.
async fn refresh(
    State(state): State<AppState>,
    Query(by): Query<ByQuery>,
) -> Result<Json<SessionBody>, ApiError> {
    let mut session = state.session.write().await;
    session.refresh().await?;
    let answer = body(&session, &state);
    drop(session);
    state
        .events
        .push(Kind::Refresh, by.author.unwrap_or_default(), "", None);

    // An amend gives a change a new commit, and with it a file list nothing
    // has read yet.
    read_ahead(state.clone());

    Ok(Json(answer))
}

fn body(session: &Session, state: &AppState) -> SessionBody {
    SessionBody {
        version: crate::version::VERSION,
        build: crate::version::LONG,
        series: session.series.clone(),
        config: state.config(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtendBody {
    /// How many commits to load. The batch size when it is missing.
    count: Option<usize>,
}

async fn extend(
    State(state): State<AppState>,
    body: Option<Json<ExtendBody>>,
) -> Result<Json<Series>, ApiError> {
    let asked = body.and_then(|b| b.count);
    let mut session = state.session.write().await;
    let count = asked.unwrap_or_else(|| session.batch_size());

    session.extend(count).await?;
    let series = session.series.clone();
    drop(session);

    // The commits that just joined are the ones the reader is about to open.
    read_ahead(state.clone());

    Ok(Json(series))
}

async fn change(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<ChangeSummary>, ApiError> {
    let session = state.session.read().await;

    session
        .series
        .changes
        .iter()
        .find(|c| c.key == key)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("no change {key} in the series")))
}

/// Which side a merge is read against. Absent means the default: the first
/// parent for a change, the auto-merge for a merge.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ViewQuery {
    /// Which patch set to read. The last one when it is missing.
    ps: Option<usize>,
    /// What to read it against.
    base: Option<String>,
    /// `ignore` leaves out the lines that differ only by whitespace.
    #[serde(default)]
    ws: Option<String>,
}

/// How to read the diff, from the query and from the configuration.
fn how(state: &AppState, ws: Option<&str>) -> crate::diff::How {
    let config = state.config();

    crate::diff::How {
        context: config.diff.context,
        syntax: config.diff.syntax,
        // The query wins for one request; the panel decides the rest.
        ignore_ws: match ws {
            Some("ignore") => crate::diff::IgnoreWs::All,
            Some("trailing") => crate::diff::IgnoreWs::Trailing,
            Some("keep") => crate::diff::IgnoreWs::None,
            _ => config.diff.ignore_whitespace,
        },
    }
}

/// A base is a word, or `ps:<n>` to read one patch set against another.
fn parse_base(value: Option<&str>) -> Result<Option<Against>, ApiError> {
    match value {
        None | Some("") | Some("default") | Some("parent") => Ok(None),
        Some("automerge") => Ok(Some(Against::Merge(Base::AutoMerge))),
        Some(other) => {
            // `parent<n>` for any n: an octopus merge has more than two, and
            // the selector offers what the commit carries.
            if let Some(number) = number_after(other, "parent") {
                return Ok(Some(Against::Merge(Base::Parent(number))));
            }
            // The number is turned into a commit by the caller, which is the
            // only place that knows the patch sets of this change.
            if let Some(number) = number_after(other, "ps:") {
                return Ok(Some(Against::Tree(format!("ps:{number}"))));
            }
            Err(ApiError::bad_request(format!(
                "base {other} is not one of parent, automerge, parent<n>, ps:<n>"
            )))
        }
    }
}

/// The number in `parent2` or `ps:3`, when the word is that one.
fn number_after(value: &str, word: &str) -> Option<usize> {
    value
        .strip_prefix(word)
        .and_then(|rest| rest.parse::<usize>().ok())
        .filter(|number| *number > 0)
}

/// Turn a `ps:<n>` placeholder into the commit of that patch set.
async fn resolve_base(
    session: &Session,
    key: &str,
    against: Option<Against>,
) -> Result<Against, ApiError> {
    let Some(against) = against else {
        return Ok(Against::Parent);
    };

    if let Against::Tree(name) = &against
        && let Some(number) = name
            .strip_prefix("ps:")
            .and_then(|n| n.parse::<usize>().ok())
    {
        let commit = session
            .target_of(key, Some(number))
            .await
            .map_err(|e| ApiError::not_found(e.to_string()))?;
        return Ok(Against::Tree(commit));
    }
    Ok(against)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MarkBody {
    reviewed: bool,
}

/// Mark a change read, or unread.
async fn mark_change(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<MarkBody>,
) -> Result<Json<ChangeSummary>, ApiError> {
    let mut session = state.session.write().await;
    session.mark_reviewed(&key, body.reviewed)?;

    session
        .series
        .changes
        .iter()
        .find(|c| c.key == key)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("no change {key} in the series")))
}

async fn files(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(view): Query<ViewQuery>,
) -> Result<Json<Vec<FileEntry>>, ApiError> {
    let session = state.session.read().await;
    let commit = target(&session, &key, view.ps).await?;
    let against = resolve_base(&session, &key, parse_base(view.base.as_deref())?).await?;

    Ok(Json(
        session
            .review_files(&commit, &against, &how(&state, view.ws.as_deref()))
            .await?,
    ))
}

/// The commit to read: a patch set when one is named, the change otherwise.
async fn target(session: &Session, key: &str, ps: Option<usize>) -> Result<String, ApiError> {
    if ps.is_some() {
        return session
            .target_of(key, ps)
            .await
            .map_err(|e| ApiError::not_found(e.to_string()));
    }
    session
        .commit_of(key)
        .ok_or_else(|| ApiError::not_found(format!("no change {key} in the series")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinesQuery {
    file: String,
    from: usize,
    to: usize,
    ps: Option<usize>,
}

/// The lines between two hunks, so the reader can open the context.
///
/// A run of any length is answered. What bounds a long one is the colour,
/// which the session leaves out past `PLAIN_RUN`, not a refusal: a reader
/// who asks for the whole of a gap gets the whole of it.
async fn lines(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<LinesQuery>,
) -> Result<Json<Vec<crate::model::Row>>, ApiError> {
    if query.to < query.from {
        return Err(ApiError::bad_request(
            "ask for a run that ends where it starts, or after".to_owned(),
        ));
    }

    let session = state.session.read().await;
    let commit = target(&session, &key, query.ps).await?;

    Ok(Json(
        session
            .lines(&commit, &query.file, query.from, query.to)
            .await?,
    ))
}

#[derive(Deserialize)]
struct RenderedQuery {
    file: String,
    ps: Option<usize>,
    base: Option<String>,
    ws: Option<String>,
}

#[derive(Serialize)]
struct Rendered {
    html: String,
}

/// A Markdown or AsciiDoc file of the version read, as HTML. See design
/// section 3.8.
async fn rendered(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<RenderedQuery>,
) -> Result<Json<Rendered>, ApiError> {
    let session = state.session.read().await;
    let commit = target(&session, &key, query.ps).await?;
    let against = resolve_base(&session, &key, parse_base(query.base.as_deref())?).await?;
    let how = how(&state, query.ws.as_deref());
    let file = &query.file;

    match session.rendered(&commit, file, &against, &how).await? {
        Rendering::Html(html) => Ok(Json(Rendered { html })),
        Rendering::Missing => Err(ApiError::not_found(format!(
            "{file} is not in this version"
        ))),
        Rendering::NotRendered => Err(ApiError::bad_request(format!(
            "{file} is neither Markdown nor AsciiDoc, so it has no rendered view"
        ))),
        Rendering::TooLarge => Err(ApiError::bad_request(format!(
            "{file} is larger than 1 MiB, so it has no rendered view"
        ))),
    }
}

/// What an HTML page of the repository may load: its own inline styles,
/// and images and fonts written inside it. No script, and no request.
const PAGE_POLICY: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:";

#[derive(Deserialize)]
struct BlobQuery {
    path: String,
    ps: Option<usize>,
    base: Option<String>,
    /// `old` reads the left side of the diff: the base that `base` names.
    side: Option<String>,
}

/// A file of the tree of either side of the diff, for the browser to draw:
/// an image file of the change, a figure of a rendered file, or an HTML
/// page. Raw bytes, not JSON. See design sections 3.8, 3.9 and 3.10.
async fn blob(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<BlobQuery>,
) -> Result<Response, ApiError> {
    let session = state.session.read().await;
    let commit = target(&session, &key, query.ps).await?;
    let path = &query.path;

    let rev = match query.side.as_deref() {
        None | Some("new") => commit,
        Some("old") => {
            let against = resolve_base(&session, &key, parse_base(query.base.as_deref())?).await?;
            session.base_of(&commit, &against).await?
        }
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "side is old or new, not {other}"
            )));
        }
    };

    match session.drawable(&rev, path).await? {
        Drawable::Found {
            bytes,
            mime,
            preview,
        } => Ok((
            StatusCode::OK,
            [
                (axum::http::header::CONTENT_TYPE, mime),
                (
                    axum::http::header::X_CONTENT_TYPE_OPTIONS,
                    "nosniff".to_owned(),
                ),
                // A file of the repository opened on its own is a page, and
                // it must run nothing on this origin. A page also reaches
                // nothing: opening a review must not touch the network.
                (
                    axum::http::header::CONTENT_SECURITY_POLICY,
                    match preview {
                        Preview::Image => "sandbox".to_owned(),
                        Preview::Page => PAGE_POLICY.to_owned(),
                    },
                ),
            ],
            bytes,
        )
            .into_response()),
        Drawable::Missing => Err(ApiError::not_found(format!(
            "{path} is not in this version"
        ))),
        Drawable::NotDrawable => Err(ApiError::bad_request(format!(
            "{path} is neither an image nor an HTML page of the tree"
        ))),
        Drawable::TooLarge => Err(ApiError::bad_request(format!(
            "{path} is larger than 16 MiB, so it is not served"
        ))),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PatchSets {
    sets: Vec<PatchSet>,
    /// What Gerrit calls this change, when the server knows it.
    gerrit: Option<GerritChange>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GerritChange {
    number: u64,
    url: String,
    project: String,
    branch: String,
    status: String,
    /// Empty when the change has none.
    topic: String,
    owner: String,
}

async fn patchsets(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<PatchSets>, ApiError> {
    let session = state.session.read().await;
    let sets = session.patch_sets(&key).await?;
    let gerrit = session
        .gerrit_change(&key)
        .await
        .map(|change| GerritChange {
            number: change.number,
            owner: change.owner.label(),
            url: change.url,
            project: change.project,
            branch: change.branch,
            status: change.status,
            topic: change.topic,
        });

    Ok(Json(PatchSets { sets, gerrit }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MergeListItem {
    commit: String,
    subject: String,
    author: String,
    date: String,
}

async fn mergelist(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Vec<MergeListItem>>, ApiError> {
    let session = state.session.read().await;
    let commit = session
        .commit_of(&key)
        .ok_or_else(|| ApiError::not_found(format!("no change {key} in the series")))?;

    let list = session
        .merge_list(&commit)
        .await?
        .into_iter()
        .map(|c| MergeListItem {
            commit: c.hash,
            subject: c.subject,
            author: c.author,
            date: c.date,
        })
        .collect();

    Ok(Json(list))
}

#[derive(Deserialize)]
struct DiffQuery {
    file: String,
    ps: Option<usize>,
    base: Option<String>,
    ws: Option<String>,
}

async fn diff(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<DiffQuery>,
) -> Result<Json<FileDiff>, ApiError> {
    let session = state.session.read().await;
    let commit = target(&session, &key, query.ps).await?;
    let against = resolve_base(&session, &key, parse_base(query.base.as_deref())?).await?;

    session
        .diff(
            &commit,
            &query.file,
            &against,
            &how(&state, query.ws.as_deref()),
        )
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("{} is not in the change", query.file)))
}

/// Who wrote the lines of the file on the left of the diff.
///
/// The interface asks for it apart from the diff, and only while the column
/// is on. A blame reads the history of the file, and the diff must not wait
/// for that.
async fn blame(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<BlameQuery>,
) -> Result<Json<crate::model::Blame>, ApiError> {
    let part = match query.part.as_deref() {
        None => crate::session::BlamePart::Whole,
        Some("recent") => crate::session::BlamePart::Recent,
        Some(other) => {
            return Err(ApiError::bad_request(format!(
                "{other} is not a part of a blame: use recent, or no part"
            )));
        }
    };
    let session = state.session.read().await;
    let commit = target(&session, &key, query.ps).await?;
    let against = resolve_base(&session, &key, parse_base(query.base.as_deref())?).await?;

    Ok(Json(
        session
            .blame(
                &commit,
                &query.file,
                &against,
                &how(&state, query.ws.as_deref()),
                part,
            )
            .await?,
    ))
}

/// The query of a diff, and the part of the blame to read.
#[derive(Deserialize)]
struct BlameQuery {
    file: String,
    ps: Option<usize>,
    base: Option<String>,
    ws: Option<String>,
    part: Option<String>,
}

#[derive(Deserialize)]
struct CommitsBody {
    commits: Vec<String>,
}

#[derive(Serialize)]
struct GerritPages {
    /// The page of the change that holds each commit, by commit.
    urls: std::collections::HashMap<String, String>,
}

/// Where Gerrit shows each of some commits.
///
/// A commit that the server does not hold is absent, and so is every commit
/// when Gerrit is off or does not answer.
async fn gerrit_commits(
    State(state): State<AppState>,
    Json(body): Json<CommitsBody>,
) -> Result<Json<GerritPages>, ApiError> {
    // Each commit goes into a query on the server, so it must be a hash and
    // nothing else.
    if let Some(bad) = body
        .commits
        .iter()
        .find(|commit| !crate::git::commit::is_object_name(commit))
    {
        return Err(ApiError::bad_request(format!(
            "{bad} is not the full hash of a commit"
        )));
    }
    let session = state.session.read().await;

    Ok(Json(GerritPages {
        urls: session.gerrit_pages(&body.commits).await,
    }))
}

/// What the REST API of Gerrit allows this run.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GerritStatus {
    rest: crate::session::RestStatus,
    /// Why it does not allow more, for the reader.
    reason: Option<String>,
    /// The address of the server, when one is known.
    base: Option<String>,
    /// An agent that listens sends in place of REST. See section 6.10.
    fallback: bool,
    /// Which way a Send goes now.
    send: crate::session::SendPath,
    /// The remarks handed to the agent that it has not reported, or that
    /// Gerrit refused.
    handed: Vec<crate::session::Handed>,
}

/// What the server waits on now: the slow calls in flight, oldest first.
/// It takes no lock of the session, so it answers while a read holds it.
async fn activity() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "waiting": crate::trace::waiting_now() }))
}

#[derive(Deserialize)]
struct TraceQuery {
    #[serde(default)]
    after: u64,
}

/// The lines of the trace after a number, for the Trace window.
async fn trace_lines(Query(query): Query<TraceQuery>) -> Json<serde_json::Value> {
    let (lines, next) = crate::trace::lines_after(query.after);
    Json(serde_json::json!({ "lines": lines, "next": next }))
}

async fn gerrit_status(State(state): State<AppState>) -> Json<GerritStatus> {
    let session = state.session.read().await;
    let rest = session.gerrit_rest().await;

    Json(GerritStatus {
        rest: rest.status,
        reason: rest.reason,
        base: rest.client.map(|c| c.base().to_owned()),
        fallback: rest.status.agent_may_send(),
        send: rest.status.send_path(state.events.agent_listens()),
        handed: session.handed(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangeThreads {
    key: String,
    /// The page of the change on Gerrit.
    url: String,
    /// Gerrit holds the version that the change carries now.
    pushed: bool,
    /// The ids of the drafts of the reader. Null without an authorization.
    drafts: Option<Vec<String>>,
    threads: Vec<crate::model::GerritThread>,
}

/// The threads of Gerrit on every change of the series that REST answers
/// for. A change it gives nothing for is left out. See section 6.8.
async fn gerrit_threads(State(state): State<AppState>) -> Json<Vec<ChangeThreads>> {
    use futures_util::stream::{self, StreamExt};

    let session = state.session.read().await;
    let session = &*session;
    // One query for every change that Gerrit was not asked about yet: one
    // at a time, each one costs a round trip over ssh.
    let keys: Vec<String> = session
        .series
        .changes
        .iter()
        .map(|c| c.key.clone())
        .collect();
    session.prime_gerrit(&keys).await;
    // Each change still costs REST a few round trips: one after the other,
    // a long series on a slow link waits many seconds for its first thread.
    let calls: Vec<_> = session
        .series
        .changes
        .iter()
        .map(|change| threads_of(session, &change.key))
        .collect();
    let out = stream::iter(calls)
        .buffered(GERRIT_CALLS)
        .filter_map(|found| async move { found })
        .collect()
        .await;
    Json(out)
}

/// The threads of Gerrit on one change, with its page and its drafts.
async fn threads_of(session: &crate::session::Session, key: &str) -> Option<ChangeThreads> {
    let threads = session.gerrit_threads_of(key).await?;
    let answer = session.gerrit_change(key).await?;
    Some(ChangeThreads {
        key: key.to_owned(),
        url: answer.url.clone(),
        pushed: session.gerrit_pushed(key).await,
        drafts: session.gerrit_drafts(&answer).await,
        threads,
    })
}

/// How many changes ask Gerrit at once.
const GERRIT_CALLS: usize = 8;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SendBody {
    /// The remarks to send. Every staged one when it is missing.
    #[serde(default)]
    ids: Option<Vec<String>>,
    /// Hand again the remarks that the agent holds. Without it they stay
    /// out, even when named: another page may not know they left.
    #[serde(default)]
    again: bool,
}

/// Only the reader sends to Gerrit. No command of the agent calls this,
/// and the socket, the way in of an agent in a sandbox, is refused. The
/// agent holds the token, so this is a convention and not a lock: the
/// draft is the lock. See section 5.8 of the design.
fn from_the_page(via: Option<axum::Extension<Via>>) -> Result<(), ApiError> {
    match via {
        Some(_) => Err(ApiError {
            status: StatusCode::FORBIDDEN,
            code: "reader_only",
            message: "only the reader sends to Gerrit, from the page".to_owned(),
        }),
        None => Ok(()),
    }
}

/// Which way a Send goes now. See section 6.10.
async fn send_path(
    state: &AppState,
    session: &crate::session::Session,
) -> crate::session::SendPath {
    session
        .gerrit_rest()
        .await
        .status
        .send_path(state.events.agent_listens())
}

/// Send the staged remarks of a change: over REST with an authorization,
/// or handed to the agent that listens without one.
async fn send_drafts(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
    Path(key): Path<String>,
    body: Option<Json<SendBody>>,
) -> Result<Json<crate::session::Sent>, ApiError> {
    from_the_page(via)?;
    let Json(SendBody { ids, again }) = body.unwrap_or_default();
    let session = state.session.read().await;
    if send_path(&state, &session).await == crate::session::SendPath::Agent {
        let sent = session.hand_drafts(&key, ids.as_deref(), again).await?;
        if !sent.handed.is_empty() {
            state.events.push_sends(std::slice::from_ref(&key));
        }
        return Ok(Json(sent));
    }
    let sent = session.send_drafts(&key, ids.as_deref()).await?;
    for id in &sent.sent {
        state
            .events
            .push(Kind::Sent, Author::Reader, &key, Some(id));
    }

    Ok(Json(sent))
}

/// The same for every change of the series, or for the remarks of the
/// body. To the agent, the whole Send goes in one wait.
async fn send_series_drafts(
    State(state): State<AppState>,
    via: Option<axum::Extension<Via>>,
    body: Option<Json<SendBody>>,
) -> Result<Json<crate::session::Sent>, ApiError> {
    from_the_page(via)?;
    let Json(SendBody { ids, again }) = body.unwrap_or_default();
    let session = state.session.read().await;
    let to_agent = send_path(&state, &session).await == crate::session::SendPath::Agent;
    let mut out = crate::session::Sent::default();
    let mut handing = Vec::new();
    for key in session.staged_keys() {
        let only: Option<Vec<String>> = ids.as_ref().map(|ids| {
            session
                .staged_ids(&key)
                .into_iter()
                .filter(|id| ids.contains(id))
                .collect()
        });
        if only.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let result = if to_agent {
            session
                .prepare_hand(&key, only.as_deref(), again)
                .await
                .map(|h| {
                    handing.push(h);
                    crate::session::Sent::default()
                })
        } else {
            session.send_drafts(&key, only.as_deref()).await
        };
        // A change that fails holds back no other one of the series.
        let sent = result.unwrap_or_else(|error| crate::session::Sent {
            failed: only
                .unwrap_or_else(|| session.staged_ids(&key))
                .into_iter()
                .map(|id| crate::session::SendFailure {
                    id,
                    error: format!("{error:#}"),
                })
                .collect(),
            ..Default::default()
        });
        for id in &sent.sent {
            state
                .events
                .push(Kind::Sent, Author::Reader, &key, Some(id));
        }
        out.sent.extend(sent.sent);
        out.failed.extend(sent.failed);
    }
    // No await from here to the push: a request cut before hands nothing,
    // and a wait wakes once, on the whole Send.
    let mut keys = Vec::new();
    for handing in handing {
        let key = handing.key().to_owned();
        let sent = session.hand(handing);
        if !sent.handed.is_empty() {
            keys.push(key);
        }
        out.failed.extend(sent.failed);
        out.handed.extend(sent.handed);
    }
    state.events.push_sends(&keys);

    Ok(Json(out))
}

/// The drafts that the agent creates for a change, ready for its tools of
/// Gerrit.
async fn outbox(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<crate::session::Outbox>, ApiError> {
    let session = state.session.read().await;

    Ok(Json(session.outbox(&key).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SentBody {
    /// The remark that the reader handed to the agent.
    id: String,
    /// The id that Gerrit gave the draft.
    #[serde(default)]
    draft: Option<String>,
    /// Why Gerrit refused it.
    #[serde(default)]
    error: Option<String>,
}

/// The agent reports a remark that the reader handed it. A remark the
/// reader did not hand is refused.
async fn agent_sent(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<SentBody>,
) -> Result<StatusCode, ApiError> {
    let failed = body.error.is_some();
    let session = state.session.read().await;
    session
        .agent_sent(&key, &body.id, body.draft, body.error)
        .await
        .map_err(|unsent| match unsent {
            crate::session::Unsent::NotHanded(message) => ApiError {
                status: StatusCode::CONFLICT,
                code: "notHanded",
                message,
            },
            crate::session::Unsent::Store(error) => ApiError::from(error),
        })?;
    drop(session);
    let kind = if failed { Kind::SendFailed } else { Kind::Sent };
    state.events.push(kind, Author::Agent, &key, Some(&body.id));

    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct FeedBody {
    comments: serde_json::Value,
    #[serde(default)]
    drafts: Option<serde_json::Value>,
}

/// The comments of Gerrit that the agent read on a change, with its own
/// credentials.
async fn feed(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<FeedBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let session = state.session.read().await;
    let count = session
        .feed(&key, &body.comments, body.drafts.as_ref())
        .await?;
    drop(session);
    state.events.push(Kind::Fed, Author::Agent, &key, None);

    Ok(Json(serde_json::json!({ "key": key, "comments": count })))
}

/// The review of a change, and where each comment lands in the patch set
/// being read.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    #[serde(flatten)]
    file: ChangeFile,
    /// One entry per comment. A comment whose place is gone is marked lost
    /// and is never dropped.
    placed: Vec<Placed>,
    /// The copies of the threads that left a version on the screen, by the
    /// id of the copy: where each one went. See section 5.6.
    moved: std::collections::HashMap<String, crate::comments::MovedTo>,
}

async fn fetch_patch_set(
    State(state): State<AppState>,
    Path((key, number)): Path<(String, usize)>,
) -> Result<Json<PatchSet>, ApiError> {
    let session = state.session.read().await;

    Ok(Json(session.fetch_patch_set(&key, number).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportQuery {
    /// `change` or `series`. The whole series by default.
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    key: Option<String>,
    /// The JSON of `qreview export --json`, for the commands of the agent
    /// on the server of a change of Gerrit.
    #[serde(default)]
    json: bool,
}

async fn export(
    State(state): State<AppState>,
    Query(query): Query<ExportQuery>,
) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;

    let session = state.session.read().await;
    if query.json {
        let value = crate::export::json(&session, query.key.as_deref()).await?;
        return Ok(Json(value).into_response());
    }
    let text = match (query.scope.as_deref(), query.key) {
        (Some("change"), Some(key)) => crate::export::change(&session, &key).await?,
        (Some("change"), None) => {
            return Err(ApiError::bad_request(
                "a change export needs the key of the change".to_owned(),
            ));
        }
        _ => crate::export::series(&session).await?,
    };
    Ok(text.into_response())
}

async fn config(State(state): State<AppState>) -> Json<crate::config::Config> {
    Json(state.config())
}

/// Write what the panel changed, and answer with the three layers folded.
///
/// The repository layer is read again afterwards, so the answer says what
/// the tool will really use, not what was asked for.
async fn save_config(
    State(state): State<AppState>,
    Json(patch): Json<serde_json::Value>,
) -> Result<Json<crate::config::Config>, ApiError> {
    // The save reads the themes directory too, so it runs off the workers.
    let root = state.root.clone();
    let fresh = tokio::task::spawn_blocking(move || crate::config::update(&root, &patch))
        .await
        .map_err(anyhow::Error::from)?
        .map_err(saving)?;
    state.notes.offer(&fresh.notes);
    *state
        .config
        .write()
        .expect("the configuration lock is poisoned") = fresh.clone();

    Ok(Json(fresh))
}

/// A change that the file would refuse is the fault of the request, not of
/// the server.
fn saving(error: anyhow::Error) -> ApiError {
    match error.downcast::<crate::config::Refused>() {
        Ok(refused) => ApiError::bad_request(refused.to_string()),
        Err(error) => error.into(),
    }
}

async fn comments(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(view): Query<ViewQuery>,
) -> Result<Json<Review>, ApiError> {
    let session = state.session.read().await;
    let subject = session
        .series
        .changes
        .iter()
        .find(|c| c.key == key)
        .map(|c| c.subject.clone())
        .unwrap_or_default();

    let mut file = session.comments(&key, &subject)?;
    let rev = target(&session, &key, view.ps).await?;
    let against = resolve_base(&session, &key, parse_base(view.base.as_deref())?).await?;

    // The threads that left a version on the screen stand there again, as
    // they were. They answer this read alone: nothing stores them twice.
    let mut on_screen = vec![rev.as_str()];
    if let Against::Tree(left) = &against {
        on_screen.push(left);
    }
    let mut moved = std::collections::HashMap::new();
    for (copy, to) in crate::comments::moved_from(&file.comments, &on_screen) {
        moved.insert(copy.id.clone(), to);
        file.comments.push(copy);
    }

    // A comment on a removed line is anchored on the base, so the placement
    // needs both trees, not only the one being read.
    let base = session.base_of(&rev, &Against::Parent).await?;
    let mut placed = anchor::place_all(&session.git, &file.comments, &rev, &base).await;

    // Another version on the left is on the screen too, and its remarks
    // stand there, on its own lines. A remark on a removed line of it
    // speaks of its parent, which no column shows.
    if let Against::Tree(left) = against {
        for (comment, place) in file.comments.iter().zip(placed.iter_mut()) {
            let on_left = comment.commit == left
                && comment.anchor.as_ref().is_some_and(|a| a.side == Side::New);
            if on_left {
                *place = Placed {
                    side: Side::Old,
                    ..anchor::place(&session.git, comment, &left, &left).await
                };
            }
        }
    }

    Ok(Json(Review {
        file,
        placed,
        moved,
    }))
}

/// What the interface reads for the remarks already on the server.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Posted {
    comments: Vec<crate::model::PostedComment>,
    /// Where each of them lands, and in which column.
    placed: Vec<Placed>,
}

/// The remarks already posted on Gerrit on the versions being read.
///
/// Read only. A change the server does not know answers with an empty list,
/// never an error: the local review must go on without Gerrit.
async fn posted(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(view): Query<ViewQuery>,
) -> Result<Json<Posted>, ApiError> {
    let session = state.session.read().await;
    let found = session.posted_comments(&key).await;

    if found.is_empty() {
        return Ok(Json(Posted {
            comments: Vec::new(),
            placed: Vec::new(),
        }));
    }

    let rev = target(&session, &key, view.ps).await?;
    // Only another version on the left carries remarks of its own. A parent
    // or a base of a merge is no patch set.
    let against = resolve_base(&session, &key, parse_base(view.base.as_deref())?).await?;
    let left = match &against {
        Against::Tree(commit) => Some(commit.clone()),
        _ => None,
    };
    let base = session.base_of(&rev, &against).await?;
    // The patch set on the right, so that the threads of older ones that
    // still wait are carried to it.
    let number = session
        .patch_sets(&key)
        .await
        .ok()
        .and_then(|sets| sets.into_iter().find(|set| set.commit == rev))
        .map(|set| set.number);
    let (comments, placed) =
        crate::gerrit::posted::on_screen(&session.git, found, &rev, &base, left.as_deref(), number)
            .await;

    Ok(Json(Posted { comments, placed }))
}

/// Is a newer qreview out?
///
/// The interface asks after it has painted, so nothing waits on this. The
/// answer is kept for the life of the run: a reader who reloads the page
/// does not send the question again.
async fn update(State(state): State<AppState>) -> Json<crate::update::Release> {
    let where_to = state.config.read().map(|c| c.update.clone()).ok();
    let Some(where_to) = where_to else {
        return Json(crate::update::Release::default());
    };

    let found = state
        .release
        .get_or_init(|| crate::update::check(&where_to, crate::version::VERSION))
        .await;

    Json(found.clone())
}

/// Every comment of the session, in the order a review reads them.
///
/// One answer for the counts on the buttons, on the changes and on the
/// files, and for the pane that lists them. Counting them four ways from
/// four places is how four numbers end up disagreeing.
async fn all_comments(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::model::ChangeComments>>, ApiError> {
    let session = state.session.read().await;

    Ok(Json(session.all_comments().await))
}

async fn add_comment(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Json(mut new): Json<NewComment>,
) -> Result<(StatusCode, Json<Comment>), ApiError> {
    if new.author == Author::Agent {
        new.agent_name = state.events.agent_name();
    }
    let session = state.session.read().await;
    let ask = new.ask;
    let comment = session.add_comment(&key, new).await?;
    let kind = match comment.is_remark() {
        true => Kind::Comment,
        false => Kind::Reply,
    };
    state
        .events
        .push(kind, comment.author, &key, Some(&comment.id));
    if ask {
        let thread = comment.parent.as_deref().unwrap_or(&comment.id);
        state
            .events
            .push(Kind::Ask, Author::Reader, &key, Some(thread));
    }

    Ok((StatusCode::CREATED, Json(comment)))
}

async fn edit_comment(
    State(state): State<AppState>,
    Path((key, id)): Path<(String, String)>,
    Json(edit): Json<EditComment>,
) -> Result<Json<Comment>, ApiError> {
    let session = state.session.read().await;
    let (kind, author) = match edit.done {
        Some(_) => (Kind::Done, edit.author),
        None => (Kind::Edited, edit.author),
    };
    let comment = session.edit_comment(&key, &id, edit).await?;
    state.events.push(kind, author, &key, Some(&id));

    Ok(Json(comment))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Deleted {
    deleted: usize,
}

/// Ask the agent to answer one thread. The agent wakes on this and on
/// nothing the reader merely writes, so a remark can be written, changed
/// and deleted in peace, and costs the agent nothing until it is asked.
async fn ask(
    State(state): State<AppState>,
    Path((key, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let session = state.session.read().await;
    let thread = match id.strip_prefix(crate::comments::GERRIT_PARENT) {
        // A thread of Gerrit is named by the comment that opens it.
        Some(gerrit) => {
            let found = session
                .gerrit_thread(&key, gerrit)
                .await
                .map_err(|error| ApiError::not_found(format!("{error:#}")))?;
            format!("{}{}", crate::comments::GERRIT_PARENT, found.id)
        }
        None => session
            .comments(&key, "")?
            .comments
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.parent.clone().unwrap_or_else(|| c.id.clone()))
            .ok_or_else(|| ApiError::not_found(format!("no comment {id}")))?,
    };
    drop(session);
    state
        .events
        .push(Kind::Ask, Author::Reader, &key, Some(&thread));

    Ok(StatusCode::ACCEPTED)
}

async fn delete_comment(
    State(state): State<AppState>,
    Path((key, id)): Path<(String, String)>,
    Query(by): Query<ByQuery>,
) -> Result<Json<Deleted>, ApiError> {
    let session = state.session.read().await;
    let who = by.author.unwrap_or_default();
    let deleted = session.delete_comment(&key, &id, who)?;
    state.events.push(Kind::Deleted, who, &key, Some(&id));

    Ok(Json(Deleted { deleted }))
}

/// Declare a new version and move its threads. See section 5.6.
///
/// Written by the agent alone: it is the one that amended.
async fn migrate(
    State(state): State<AppState>,
    Json(request): Json<crate::migrate::Request>,
) -> Result<Json<crate::migrate::Outcome>, ApiError> {
    let mut session = state.session.write().await;
    let outcome = crate::migrate::run(&mut session, request).await?;
    drop(session);

    state.events.push_migrated(
        &outcome.key,
        crate::events::Versions {
            from: &outcome.from,
            to: &outcome.to,
            from_key: &outcome.from_key,
        },
    );
    for id in &outcome.replies {
        state
            .events
            .push(Kind::Reply, Author::Agent, &outcome.key, Some(id));
    }
    read_ahead(state.clone());

    Ok(Json(outcome))
}

#[derive(Deserialize)]
struct MapRequest {
    from: String,
    to: String,
    places: Vec<crate::migrate::Place>,
}

#[derive(Serialize)]
struct Mapped {
    places: Vec<Option<crate::migrate::Place>>,
}

/// Where places of one version stand in the next. See section 5.6.
async fn map_places(
    State(state): State<AppState>,
    Json(request): Json<MapRequest>,
) -> Result<Json<Mapped>, ApiError> {
    let session = state.session.read().await;
    let places =
        crate::migrate::map_places(&session, &request.from, &request.to, &request.places).await?;

    Ok(Json(Mapped { places }))
}

/// Who asks, on a route with no body to say it in.
#[derive(Deserialize)]
struct ByQuery {
    author: Option<Author>,
}

#[derive(Deserialize)]
struct EventsQuery {
    after: Option<u64>,
    /// `agent` on a wait of `qreview wait`, so the server knows one listens.
    /// `reader` on a wait of the page, so the server knows the page is open.
    who: Option<String>,
    /// The `state` of the last answer that the party got.
    state: Option<String>,
    /// How long to hold the wait, in milliseconds, when the party has less
    /// time than the server would hold it: `qreview wait --timeout 1`.
    wait: Option<u64>,
    /// The name of the agent: `qreview wait --agent <name>`.
    agent: Option<String>,
}

/// How long a wait on the events is held before it answers empty. Short
/// enough that a proxy or a browser never gives up on it first.
const EVENTS_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The writes after a number, as soon as there is one. See section 8.3.
///
/// The session lock is not held: a wait of 30 seconds must not stop a
/// refresh.
async fn events(State(state): State<AppState>, Query(query): Query<EventsQuery>) -> Json<Batch> {
    if query.who.as_deref() == Some("agent")
        && let Some(name) = &query.agent
    {
        state.events.agent_named(name);
    }
    let mut agent = (query.who.as_deref() == Some("agent")).then(|| state.events.agent_waits());
    let _page = (query.who.as_deref() == Some("reader")).then(|| state.events.page_waits());

    let batch = state
        .events
        .after(
            query.after,
            query.wait.map_or(EVENTS_WAIT, |ms| {
                EVENTS_WAIT.min(std::time::Duration::from_millis(ms))
            }),
            query.state.as_deref(),
        )
        .await;
    // Reached only when the agent did not hang up, which drops this future.
    if let Some(agent) = &mut agent {
        agent.answered();
    }
    Json(batch)
}

/// Ask the agent to fix the change. See section 5.7.
#[derive(Deserialize, Default)]
struct FixQuery {
    /// One thread to fix, such as `gerrit:<id>`: the Apply of a thread.
    #[serde(default)]
    thread: Option<String>,
}

async fn fix(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<FixQuery>,
) -> Result<StatusCode, ApiError> {
    let session = state.session.read().await;
    if !session.series.changes.iter().any(|c| c.key == key) {
        return Err(ApiError::not_found(format!(
            "no change {key} in the series"
        )));
    }
    drop(session);
    hand_fix(&state, &key, query.thread.as_deref())
}

/// Ask the agent to fix every change of the series. See section 5.7.
async fn fix_series(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    // An empty key names the whole series, as on a refresh.
    hand_fix(&state, "", None)
}

fn hand_fix(state: &AppState, key: &str, thread: Option<&str>) -> Result<StatusCode, ApiError> {
    if !state.events.agent_listens() {
        return Err(ApiError {
            status: StatusCode::CONFLICT,
            code: "noAgent",
            message: "no agent listens. Start one with `qreview wait`".to_owned(),
        });
    }
    state.events.push(Kind::Fix, Author::Reader, key, thread);

    Ok(StatusCode::ACCEPTED)
}

/// Delete the done threads of the change.
async fn clean(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Deleted>, ApiError> {
    let session = state.session.read().await;
    let current = session
        .commit_of(&key)
        .ok_or_else(|| ApiError::not_found(format!("no change {key} in the series")))?;
    let deleted = crate::comments::clean(&session.store, &key, &current)?;
    drop(session);
    state.events.push(Kind::Clean, Author::Reader, &key, None);

    Ok(Json(Deleted { deleted }))
}

/// One error shape for every route.
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn not_found(message: String) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "notFound",
            message,
        }
    }

    fn bad_request(message: String) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "badRequest",
            message,
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "failed",
            message: error.to_string(),
        }
    }
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    error: ErrorFields<'a>,
}

#[derive(Serialize)]
struct ErrorFields<'a> {
    code: &'a str,
    message: &'a str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorFields {
                code: self.code,
                message: &self.message,
            },
        };

        (self.status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::lang::Languages;
    use crate::series::Options;
    use crate::testutil::{Repo, build_repo, commit};

    const TOKEN: &str = "0123456789abcdef";

    #[test]
    fn a_refused_preference_is_a_bad_request() {
        let refused = saving(crate::config::Refused("no".to_owned()).into());
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);

        let failed = saving(anyhow::anyhow!("the disk is full"));
        assert_eq!(failed.status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// The reader clicks a change and waits for its file list. The task
    /// reads the rest of the series while they read the first one, so the
    /// next click has nothing to wait for.
    #[tokio::test]
    async fn every_change_but_the_first_is_read_before_it_is_asked_for() {
        let repo = build_repo(&[
            commit("first: start").file("src/a.c", "int a;\n"),
            commit("second: go on").file("src/a.c", "int b;\n"),
            commit("third: and on").file("src/a.c", "int c;\n"),
        ])
        .await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());

        assert_eq!(state.session.read().await.lists.count(), 0);
        // Nothing has asked the server anything, so the task reads at once
        // after its first hold. See `QUIET`.
        read_ahead(state.clone()).await.unwrap();

        // The page opens on the newest change, and asks for that one itself.
        let session = state.session.read().await;
        assert_eq!(session.series.changes.len(), 3);
        assert_eq!(session.lists.count(), 2);
    }

    /// The reader is what the server is for. The task that reads ahead of
    /// them must never take the git a click is waiting on.
    #[tokio::test]
    async fn the_task_holds_while_the_server_is_answering() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());

        let answering = InHand::new(state.clone());
        let reading = read_ahead(state.clone());

        // A request in hand is not a quiet server, however long it runs.
        tokio::time::sleep(QUIET * 2).await;
        assert_eq!(state.session.read().await.lists.count(), 0);

        drop(answering);
        reading.await.unwrap();
        assert!(state.session.read().await.lists.count() > 0);
    }

    /// A trace goes into a log or a bug report. The token must not.
    #[test]
    fn a_traced_address_carries_no_token() {
        let uri = |text: &str| text.parse::<axum::http::Uri>().unwrap();

        assert_eq!(without_token(&uri("/?t=secret")), "/");
        assert_eq!(
            without_token(&uri("/api/changes/I1/diff?file=a.c&t=secret")),
            "/api/changes/I1/diff?file=a.c"
        );
        assert_eq!(without_token(&uri("/api/session")), "/api/session");
    }

    /// A server whose comment store is a temporary directory. A test must
    /// never write into the state directory of the person running it.
    async fn server(repo: &Repo) -> Router {
        let session = session_of(repo, Options::new()).await;

        app(AppState::new(session, TOKEN.to_owned()))
    }

    async fn session_of(repo: &Repo, opts: Options) -> Session {
        let store = crate::store::Store::at(repo.path().join(".qreview-test").as_path());
        // No test talks to a server. A fixture with an ssh remote would
        // otherwise wait on a real Gerrit that is not there.
        let opts = Options {
            gerrit: false,
            ..opts
        };

        Session::with(
            repo.path(),
            &opts,
            Languages::new(),
            std::sync::Arc::new(crate::highlight::Highlighter::new()),
            Some(store),
        )
        .await
        .unwrap()
    }

    async fn fixture() -> Repo {
        build_repo(&[
            commit("first: start").file("src/a.blk", "one\ntwo\n"),
            commit("second: go on")
                .file("src/a.blk", "one\nTWO\n")
                .change_id("I8f3ac21"),
        ])
        .await
    }

    fn get(uri: &str) -> Request<Body> {
        Request::builder().uri(uri).body(Body::empty()).unwrap()
    }

    fn get_with_cookie(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header(header::COOKIE, format!("{}={token}", auth::COOKIE))
            .body(Body::empty())
            .unwrap()
    }

    /// The paths of a file list, without the commit message.
    ///
    /// Every change carries one, and a test about the files of a tree does
    /// not care about it.
    fn tree_paths(files: &serde_json::Value) -> Vec<&str> {
        files
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap())
            .filter(|path| *path != crate::commitmsg::PATH)
            .collect()
    }

    #[tokio::test]
    async fn a_page_load_reads_the_themes_again() {
        let repo = fixture().await;
        let themes = tempfile::tempdir().unwrap();
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned())
            .with_themes(Some(themes.path().to_owned()));

        let (_, before) = json(app(state.clone()), get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(
            before["config"]["ui"]["themes"]["midnight"],
            serde_json::Value::Null
        );

        let midnight = ":root { color-scheme: dark; --page: #000010; }";
        std::fs::write(themes.path().join("midnight.css"), midnight).unwrap();
        let (_, after) = json(app(state), get_with_cookie("/api/session", TOKEN)).await;

        assert_eq!(
            after["config"]["ui"]["themes"]["midnight"]["colors"]["page"],
            "#000010"
        );
    }

    #[tokio::test]
    async fn a_broken_theme_is_said_once_across_reloads() {
        let repo = fixture().await;
        let themes = tempfile::tempdir().unwrap();
        std::fs::write(themes.path().join("broken.css"), ":root { --page: red; }").unwrap();
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned())
            .with_themes(Some(themes.path().to_owned()));

        for _ in 0..2 {
            json(app(state.clone()), get_with_cookie("/api/session", TOKEN)).await;
        }

        let said = state.notes.take();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("broken.css:1"), "{said:?}");
        assert_eq!(said[1], crate::theme::HINT);
    }

    async fn json(app: Router, request: Request<Body>) -> (StatusCode, serde_json::Value) {
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);

        (status, value)
    }

    #[tokio::test]
    async fn a_request_without_the_token_is_refused() {
        let repo = fixture().await;
        let response = server(&repo)
            .await
            .oneshot(get("/api/session"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_wrong_token_is_refused() {
        let repo = fixture().await;
        let response = server(&repo)
            .await
            .oneshot(get("/api/session?t=wrong"))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_token_in_the_query_hands_over_a_cookie() {
        let repo = fixture().await;
        let response = server(&repo)
            .await
            .oneshot(get(&format!("/api/session?t={TOKEN}")))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .expect("the first load must set the cookie")
            .to_str()
            .unwrap();
        assert!(cookie.contains(TOKEN), "{cookie}");
        assert!(cookie.contains("HttpOnly"), "{cookie}");
    }

    #[tokio::test]
    async fn the_cookie_alone_is_enough_afterwards() {
        let repo = fixture().await;
        let response = server(&repo)
            .await
            .oneshot(get_with_cookie("/api/session", TOKEN))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get(header::SET_COOKIE).is_none());
    }

    #[tokio::test]
    async fn the_cookie_is_named_after_the_port() {
        let repo = fixture().await;
        let request = Request::builder()
            .uri(format!("/api/session?t={TOKEN}"))
            .header(header::HOST, "127.0.0.1:4000")
            .body(Body::empty())
            .unwrap();
        let response = server(&repo).await.oneshot(request).await.unwrap();

        let cookie = response.headers().get(header::SET_COOKIE).unwrap();
        let cookie = cookie.to_str().unwrap();
        assert!(
            cookie.starts_with(&format!("{}_4000={TOKEN};", auth::COOKIE)),
            "{cookie}"
        );
    }

    #[tokio::test]
    async fn the_cookie_of_another_server_on_the_loopback_is_ignored() {
        // A browser sends the cookies of every port of a host, so the page
        // of each server carries the cookie of the other one too.
        let repo = fixture().await;
        let request = Request::builder()
            .uri("/api/session")
            .header(header::HOST, "127.0.0.1:4000")
            .header(
                header::COOKIE,
                format!(
                    "{c}_4001=other; {c}_4000={TOKEN}; {c}=stale",
                    c = auth::COOKIE
                ),
            )
            .body(Body::empty())
            .unwrap();
        let response = server(&repo).await.oneshot(request).await.unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_session_route_answers_with_the_series() {
        let repo = fixture().await;
        let (status, body) =
            json(server(&repo).await, get_with_cookie("/api/session", TOKEN)).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["series"]["changes"][0]["subject"], "second: go on");
        assert_eq!(body["series"]["changes"][0]["key"], "I8f3ac21");
        assert_eq!(body["series"]["changes"][0]["isMerge"], false);
        assert!(body["series"]["boundary"]["kind"].is_string());
        // The tooltip on the version needs the commit under it. A build
        // outside a checkout has none, so only the release is promised.
        assert_eq!(body["version"], crate::version::VERSION);
        assert!(
            body["build"]
                .as_str()
                .unwrap()
                .starts_with(crate::version::VERSION)
        );
    }

    /// A repository whose working tree has a tracked change that is not
    /// committed, and a file nobody has added.
    async fn dirty() -> Repo {
        let repo = fixture().await;
        std::fs::write(repo.path().join("src/a.blk"), "one\nTWO\nthree\n").unwrap();
        std::fs::write(repo.path().join("untracked.txt"), "not added\n").unwrap();

        repo
    }

    #[tokio::test]
    async fn the_work_that_is_not_committed_stands_at_the_top_of_the_series() {
        let repo = dirty().await;
        let (status, body) =
            json(server(&repo).await, get_with_cookie("/api/session", TOKEN)).await;

        assert_eq!(status, StatusCode::OK);
        let first = &body["series"]["changes"][0];
        assert_eq!(first["key"], "working-tree");
        assert_eq!(first["subject"], "Uncommitted changes");
        assert_eq!(first["worktree"], true);
        // The commits are still there, under it.
        assert_eq!(body["series"]["changes"][1]["key"], "I8f3ac21");
    }

    #[tokio::test]
    async fn the_diff_of_the_working_tree_is_what_is_not_committed() {
        let repo = dirty().await;
        let app = server(&repo).await;
        let (status, files) = json(
            app,
            get_with_cookie("/api/changes/working-tree/files", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        // No `/COMMIT_MSG`: the message on the synthetic commit is a label
        // this tool wrote, not a message anybody reviews.
        assert_eq!(tree_paths(&files), ["src/a.blk"]);
        assert_eq!(
            files.as_array().unwrap().len(),
            1,
            "the working tree has no commit message to review"
        );

        let (_, diff) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/working-tree/diff?file=src/a.blk", TOKEN),
        )
        .await;
        let rows = &diff["hunks"][0]["rows"];
        let texts: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["text"].as_str().unwrap())
            .collect();

        assert!(texts.contains(&"TWO"), "the change on the disk is shown");
        assert!(!texts.contains(&"not added"), "an untracked file is not");
    }

    #[tokio::test]
    async fn a_clean_working_tree_adds_nothing() {
        let repo = fixture().await;
        let (_, body) = json(server(&repo).await, get_with_cookie("/api/session", TOKEN)).await;

        assert_eq!(body["series"]["changes"][0]["key"], "I8f3ac21");
    }

    #[tokio::test]
    async fn no_worktree_leaves_the_series_to_the_commits() {
        let repo = dirty().await;
        let opts = Options {
            worktree: false,
            ..Options::new()
        };
        let app = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let (_, body) = json(app, get_with_cookie("/api/session", TOKEN)).await;

        assert_eq!(body["series"]["changes"][0]["key"], "I8f3ac21");
    }

    #[tokio::test]
    async fn a_series_read_from_another_revision_ignores_the_tree() {
        // The tree sits on HEAD. A series read from HEAD~1 has nothing to do
        // with it, and diffing the two would be a diff of unrelated things.
        let repo = dirty().await;
        let opts = Options {
            rev: Some("HEAD~1".to_owned()),
            ..Options::new()
        };
        let app = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let (_, body) = json(app, get_with_cookie("/api/session", TOKEN)).await;

        let keys: Vec<&str> = body["series"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["key"].as_str().unwrap())
            .collect();
        assert!(!keys.contains(&"working-tree"), "{keys:?}");
    }

    #[tokio::test]
    async fn a_remark_on_the_working_tree_is_kept_under_one_key() {
        let repo = dirty().await;
        let app = server(&repo).await;

        let (status, _) = json(
            app,
            post(
                "/api/changes/working-tree/comments",
                r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"body":"why shout"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);

        // The tree moves, so the synthetic commit does. The remark does not:
        // it is filed under the key, and anchored on the line.
        std::fs::write(repo.path().join("src/a.blk"), "zero\none\nTWO\nthree\n").unwrap();

        let (_, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/working-tree/comments", TOKEN),
        )
        .await;

        assert_eq!(body["comments"][0]["body"], "why shout");
        assert_eq!(body["placed"][0]["line"], 3, "the line moved down by one");
        assert_eq!(body["placed"][0]["lost"], false);
    }

    #[tokio::test]
    async fn the_file_list_carries_the_counts_and_the_language() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/files", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body[0]["path"], "/COMMIT_MSG", "the message comes first");
        assert_eq!(body[1]["path"], "src/a.blk");
        assert_eq!(body[1]["language"], "c");
        assert_eq!(body[1]["added"], 1);
        assert_eq!(body[1]["removed"], 1);
    }

    #[tokio::test]
    async fn the_diff_route_answers_with_the_rows() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/diff?file=src/a.blk", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["path"], "src/a.blk",
            "the file fields are flattened in"
        );
        let rows = &body["hunks"][0]["rows"];
        assert_eq!(rows[0]["kind"], "context");
        assert_eq!(rows[1]["kind"], "remove");
        assert_eq!(rows[2]["text"], "TWO");
    }

    #[tokio::test]
    async fn the_rows_arrive_already_highlighted() {
        let repo = build_repo(&[
            commit("first").file("src/net.blk", "int a = 1;\n/* note */\n"),
            commit("second")
                .file("src/net.blk", "int a = 2;\n/* note */\n")
                .change_id("Icolors"),
        ])
        .await;

        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/Icolors/diff?file=src/net.blk", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let rows = body["hunks"][0]["rows"].as_array().unwrap();
        let added = rows.iter().find(|r| r["kind"] == "add").unwrap();
        let classes: Vec<_> = added["tokens"]
            .as_array()
            .expect("an added row carries its spans")
            .iter()
            .map(|t| t["cls"].as_str().unwrap().to_owned())
            .collect();

        // .blk is C by the map alone. No grammar knows the extension.
        assert!(
            classes
                .iter()
                .any(|c| c.starts_with("tok-storage") || c.starts_with("tok-keyword")),
            "{classes:?}"
        );
        assert!(
            classes.iter().any(|c| c.starts_with("tok-constant")),
            "the number is a constant: {classes:?}"
        );

        let context = rows.iter().find(|r| r["kind"] == "context").unwrap();
        let comment: Vec<_> = context["tokens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["cls"].as_str().unwrap().to_owned())
            .collect();
        assert!(
            comment.iter().any(|c| c.starts_with("tok-comment")),
            "{comment:?}"
        );
    }

    #[tokio::test]
    async fn a_file_the_change_does_not_touch_is_a_named_error() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/diff?file=nope.txt", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "notFound");
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("nope.txt")
        );
    }

    #[tokio::test]
    async fn an_unknown_change_is_a_named_error() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/Inope/files", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"]["code"], "notFound");
    }

    async fn merged() -> Repo {
        build_repo(&[
            commit("base").file("f", "a\nb\nc\n"),
            commit("side work")
                .on_branch("side")
                .file("f", "a\nB2\nc\n")
                .file("only-side.txt", "side\n"),
            commit("main work")
                .on_branch("main")
                .file("f", "a\nB1\nc\n"),
            crate::testutil::merge("Merge side into main")
                .from("side")
                .file("f", "a\nRESOLVED\nc\n"),
        ])
        .await
    }

    /// The merge of `merged()`, which is the change the series ends on.
    fn merge_key(session: &serde_json::Value) -> String {
        let changes = session["series"]["changes"].as_array().unwrap();
        let last = changes.last().expect("the merge is a change of the series");

        assert_eq!(last["isMerge"], true);
        last["key"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn the_merge_is_a_change_and_reads_against_the_auto_merge() {
        let repo = merged().await;
        let server = server(&repo).await;
        let (_, session) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;

        let key = merge_key(&session);
        // The walk stops under the merge, on its first parent.
        assert_eq!(session["series"]["boundary"]["kind"], "merge");
        assert_eq!(
            session["series"]["boundary"]["commit"],
            session["series"]["changes"][0]["parents"][0]
        );

        let (status, files) = json(
            server,
            get_with_cookie(&format!("/api/changes/{key}/files"), TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            tree_paths(&files),
            ["f"],
            "the auto-merge shows the resolution alone"
        );
    }

    #[tokio::test]
    async fn the_base_selector_changes_what_the_merge_shows() {
        let repo = merged().await;
        let server = server(&repo).await;
        let (_, session) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        let m = merge_key(&session);

        let (_, first) = json(
            server.clone(),
            get_with_cookie(&format!("/api/changes/{m}/files?base=parent1"), TOKEN),
        )
        .await;
        let mut paths = tree_paths(&first);
        paths.sort_unstable();
        assert_eq!(paths, ["f", "only-side.txt"], "the whole branch");

        let (status, body) = json(
            server,
            get_with_cookie(&format!("/api/changes/{m}/files?base=nonsense"), TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"]["code"], "badRequest");
    }

    #[tokio::test]
    async fn the_merge_list_names_the_commits_it_brings_in() {
        let repo = merged().await;
        let server = server(&repo).await;
        let (_, session) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        let m = merge_key(&session);

        let (status, body) = json(
            server,
            get_with_cookie(&format!("/api/changes/{m}/mergelist"), TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body[0]["subject"], "side work");
    }

    /// The left of the diff is the parent, and each of its lines names the
    /// commit that wrote it, with what the tooltip shows.
    #[tokio::test]
    async fn the_blame_names_who_wrote_each_line_on_the_left() {
        let repo = build_repo(&[
            commit("first: start").file("a.txt", "one\ntwo\nthree\n"),
            commit("second: change a line")
                .body("Why the line changed.")
                .file("a.txt", "one\nTWO\nthree\n")
                .author("Second Author", "second@example.com"),
            commit("third: add a line")
                .file("a.txt", "one\nTWO\nthree\nfour\n")
                .file("new.txt", "new\n")
                .change_id("Iblame"),
        ])
        .await;
        let first = repo.sha("HEAD~2").await;
        let second = repo.sha("HEAD~1").await;
        let server = server(&repo).await;

        let (status, blame) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iblame/blame?file=a.txt", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let commits = blame["commits"].as_array().unwrap();
        assert_eq!(commits.len(), 2);

        assert_eq!(commits[0]["commit"], first.as_str());
        assert_eq!(commits[0]["author"], "Test Author");
        assert_eq!(commits[0]["path"], "a.txt");
        assert_eq!(
            commits[0]["ranges"],
            serde_json::json!([
                { "start": 1, "end": 1, "origin": 1 },
                { "start": 3, "end": 3, "origin": 3 },
            ])
        );

        assert_eq!(commits[1]["commit"], second.as_str());
        assert_eq!(commits[1]["author"], "Second Author");
        assert_eq!(commits[1]["email"], "second@example.com");
        assert!(
            commits[1]["date"]
                .as_str()
                .unwrap()
                .starts_with("2026-01-01T")
        );
        assert!(
            commits[1]["message"]
                .as_str()
                .unwrap()
                .starts_with("second: change a line\n\nWhy the line changed.")
        );

        // A file the change adds has no left side, and the message is no
        // file of the history.
        for file in ["new.txt", "/COMMIT_MSG"] {
            let (status, blame) = json(
                server.clone(),
                get_with_cookie(&format!("/api/changes/Iblame/blame?file={file}"), TOKEN),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{file}");
            assert_eq!(blame["commits"], serde_json::json!([]), "{file}");
        }
    }

    /// The recent part names only the lines that the series wrote, at once.
    /// The whole blame takes the others from the history under the series.
    #[tokio::test]
    async fn the_recent_part_of_a_blame_stops_at_the_series() {
        let repo = build_repo(&[
            commit("first: start").file("a.txt", "one\ntwo\nthree\n"),
            commit("second: change a line").file("a.txt", "one\nTWO\nthree\n"),
            commit("third: change a line")
                .file("a.txt", "one\nTWO\nTHREE\n")
                .change_id("Ithird"),
            commit("fourth: add a line")
                .file("a.txt", "one\nTWO\nTHREE\nfour\n")
                .change_id("Ifourth"),
        ])
        .await;
        let first = repo.sha("HEAD~3").await;
        let second = repo.sha("HEAD~2").await;
        let third = repo.sha("HEAD~1").await;
        let opts = Options {
            base: Some(second.clone()),
            ..Options::new()
        };
        let app = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let lines = |blame: &serde_json::Value| -> Vec<(String, u64, u64)> {
            let mut out: Vec<(String, u64, u64)> = blame["commits"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|c| {
                    c["ranges"].as_array().unwrap().iter().map(|r| {
                        (
                            c["commit"].as_str().unwrap().to_owned(),
                            r["start"].as_u64().unwrap(),
                            r["end"].as_u64().unwrap(),
                        )
                    })
                })
                .collect();
            out.sort_by_key(|(_, start, _)| *start);
            out
        };
        let ask = |url: &str| json(app.clone(), get_with_cookie(url, TOKEN));

        let (status, recent) = ask("/api/changes/Ifourth/blame?file=a.txt&part=recent").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(lines(&recent), [(third.clone(), 3, 3)]);

        let (_, whole) = ask("/api/changes/Ifourth/blame?file=a.txt").await;
        assert_eq!(
            lines(&whole),
            [
                (first.clone(), 1, 1),
                (second.clone(), 2, 2),
                (third.clone(), 3, 3)
            ]
        );

        // The oldest change stands on the base: all of its left is history.
        let (_, recent) = ask("/api/changes/Ithird/blame?file=a.txt&part=recent").await;
        assert_eq!(lines(&recent), []);
        let (_, whole) = ask("/api/changes/Ithird/blame?file=a.txt").await;
        assert_eq!(
            lines(&whole),
            [(first.clone(), 1, 1), (second, 2, 2), (first, 3, 3)]
        );

        let (status, _) = ask("/api/changes/Ithird/blame?file=a.txt&part=old").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// Gerrit is off in every test, so no commit has a page. A word that is
    /// not a hash never reaches a query.
    #[tokio::test]
    async fn the_pages_of_commits_ask_for_hashes_and_need_gerrit() {
        let repo = fixture().await;
        let head = repo.sha("HEAD").await;
        let server = server(&repo).await;

        let (status, pages) = json(
            server.clone(),
            post(
                "/api/gerrit/commits",
                &format!(r#"{{ "commits": ["{head}"] }}"#),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(pages, serde_json::json!({ "urls": {} }));

        let (status, _) = json(
            server,
            post("/api/gerrit/commits", r#"{ "commits": ["HEAD OR x"] }"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// The left of a renamed file is the old path, so the blame reads that
    /// one.
    #[tokio::test]
    async fn the_blame_of_a_renamed_file_reads_its_old_path() {
        let repo = build_repo(&[
            commit("first: start").file("old.txt", "one\ntwo\nthree\nfour\n"),
            commit("second: rename")
                .delete("old.txt")
                .file("new.txt", "one\ntwo\nthree\nfour\nfive\n")
                .change_id("Irename"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, blame) = json(
            server,
            get_with_cookie("/api/changes/Irename/blame?file=new.txt", TOKEN),
        )
        .await;

        assert_eq!(blame["commits"][0]["path"], "old.txt");
        assert_eq!(blame["commits"][0]["ranges"][0]["end"], 4);
    }

    /// The auto-merge is a tree that no commit holds, so it has no history.
    /// A parent of the merge is a commit, and it has one.
    #[tokio::test]
    async fn a_merge_has_a_blame_on_a_parent_and_none_on_the_auto_merge() {
        let repo = merged().await;
        let server = server(&repo).await;
        let (_, session) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        let m = merge_key(&session);

        let (status, auto) = json(
            server.clone(),
            get_with_cookie(&format!("/api/changes/{m}/blame?file=f"), TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(auto["commits"], serde_json::json!([]));

        let (_, first) = json(
            server,
            get_with_cookie(
                &format!("/api/changes/{m}/blame?file=f&base=parent1"),
                TOKEN,
            ),
        )
        .await;
        let lines: Vec<u64> = first["commits"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|c| c["ranges"].as_array().unwrap().clone())
            .map(|r| r["end"].as_u64().unwrap() - r["start"].as_u64().unwrap() + 1)
            .collect();
        assert_eq!(lines.iter().sum::<u64>(), 3, "every line of the parent");
    }

    fn post(uri: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    fn send(method: &str, uri: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    const LINE_COMMENT: &str = r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"body":"this reads wrong"}"#;

    #[tokio::test]
    async fn a_line_comment_records_where_it_sits() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (status, body) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(body["body"], "this reads wrong");
        assert_eq!(body["anchor"]["file"], "src/a.blk");
        assert_eq!(body["anchor"]["startLine"], 2);
        assert!(
            body["anchor"]["blob"].is_string(),
            "the blob is what the anchor is read from: {body}"
        );
        assert!(
            body["anchor"]["lineHash"]
                .as_str()
                .unwrap()
                .starts_with("sha256:"),
            "{body}"
        );
        assert!(
            body["anchor"]["context"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!("TWO")),
            "the context must hold the line itself: {body}"
        );

        let (_, back) = json(
            server,
            get_with_cookie("/api/changes/I8f3ac21/comments", TOKEN),
        )
        .await;
        assert_eq!(back["comments"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_comment_with_no_text_is_refused() {
        let repo = fixture().await;
        let (status, _) = json(
            server(&repo).await,
            post(
                "/api/changes/I8f3ac21/comments",
                r#"{"scope":"change","body":"   "}"#,
            ),
        )
        .await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn the_agent_cannot_send_to_gerrit_through_the_socket() {
        let repo = fixture().await;
        let (status, body) = json(
            on_socket(server(&repo).await),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;

        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "reader_only");
    }

    #[tokio::test]
    async fn without_an_agent_command_the_page_starts_nothing() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (status, body) = json(server.clone(), get_with_cookie("/api/agent", TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["state"], "absent");
        assert_eq!(body["command"], serde_json::Value::Null);

        let (status, body) = json(server, post("/api/agent/start", "")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    /// An agent in a sandbox must not drive an agent outside it.
    #[tokio::test]
    async fn the_routes_of_the_agent_refuse_the_socket() {
        let repo = fixture().await;
        let server = on_socket(server(&repo).await);

        for request in [
            get_with_cookie("/api/agent", TOKEN),
            post("/api/agent/start", ""),
            post("/api/agent/stop", ""),
            get_with_cookie("/api/agent/tty", TOKEN),
        ] {
            let uri = request.uri().clone();
            let (status, body) = json(server.clone(), request).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{uri}");
            assert_eq!(body["error"]["code"], "reader_only", "{uri}");
        }
    }

    #[tokio::test]
    async fn the_agent_reads_the_version_that_the_page_shows() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (_, before) = json(server.clone(), get_with_cookie("/api/view", TOKEN)).await;
        assert_eq!(before["reading"], serde_json::Value::Null, "{before}");
        let first = &before["series"][0];
        assert!(
            first["commit"].as_str().is_some_and(|c| c.len() == 40),
            "{before}"
        );

        let view = serde_json::json!({
            "key": first["key"], "commit": first["commit"], "base": "abc", "patchSet": 2,
        });
        let (status, _) = json(server.clone(), send("PUT", "/api/view", &view.to_string())).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        // The agent in a sandbox reads it on the socket.
        let (status, after) = json(on_socket(server), get_with_cookie("/api/view", TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(after["reading"]["commit"], first["commit"]);
        assert_eq!(after["reading"]["base"], "abc");
        assert_eq!(after["reading"]["patchSet"], 2);
        assert_eq!(after["reading"]["subject"], first["subject"]);
    }

    #[tokio::test]
    async fn only_the_page_says_what_the_reader_reads() {
        let repo = fixture().await;
        let body = r#"{"key":"I8f3ac21","commit":"abc"}"#;

        let (status, answer) = json(
            on_socket(server(&repo).await),
            send("PUT", "/api/view", body),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(answer["error"]["code"], "reader_only");

        let (status, _) = json(
            server(&repo).await,
            send("PUT", "/api/view", r#"{"key":"","commit":""}"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_page_starts_and_stops_the_agent_and_the_events_follow() {
        let repo = fixture().await;
        let argv = ["sh", "-c", "read line"].map(str::to_owned).to_vec();
        let launcher = crate::launch::Launcher::new(Some(argv), [], repo.path().to_owned());
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned())
            .with_launcher(launcher);
        let server = app(state.clone());
        let start = state
            .events
            .after(None, std::time::Duration::ZERO, None)
            .await;

        let (status, body) = json(server.clone(), post("/api/agent/start", "")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["state"], "running");
        let (status, _) = json(server.clone(), post("/api/agent/start", "")).await;
        assert_eq!(status, StatusCode::CONFLICT, "one agent at a time");

        let woke = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            state.events.after(
                Some(start.next),
                std::time::Duration::from_secs(30),
                Some(&start.state),
            ),
        )
        .await
        .expect("the page did not hear of the start");
        assert_eq!(woke.process, crate::launch::State::Running);

        let (status, body) = json(server, post("/api/agent/stop", "")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["state"], "exited");
    }

    #[tokio::test]
    async fn a_run_without_gerrit_says_why_it_sends_nothing() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (_, status) = json(server.clone(), get_with_cookie("/api/gerrit/status", TOKEN)).await;
        assert_eq!(status["rest"], "off");

        let (code, body) = json(server, post("/api/changes/I8f3ac21/gerrit/send", "{}")).await;
        assert_ne!(code, StatusCode::OK);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Gerrit is off"),
            "{body}"
        );
    }

    /// The fixture as Gerrit holds it: the change `I8f3ac21` at its head,
    /// as patch set 1, and REST in the state given, with no client.
    async fn held_on_gerrit(repo: &Repo, rest: crate::session::RestStatus) -> AppState {
        let session = session_of(repo, Options::new()).await;
        let change = repo.on_gerrit("I8f3ac21", 12321, "HEAD").await;
        session.hold_gerrit(change, Vec::new()).await;
        session.hold_rest(rest).await;
        AppState::new(session, TOKEN.to_owned())
    }

    /// Stage a remark for Gerrit on the second line, and answer its id.
    async fn staged(server: &Router) -> String {
        let (code, remark) = json(
            server.clone(),
            post(
                "/api/changes/I8f3ac21/comments",
                r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"endLine":2,
                    "body":"Name it after what it does.","gerrit":{}}"#,
            ),
        )
        .await;
        assert_eq!(code, StatusCode::CREATED, "{remark}");
        remark["id"].as_str().unwrap().to_owned()
    }

    async fn kinds(state: &AppState) -> Vec<Kind> {
        let batch = state
            .events
            .after(Some(0), std::time::Duration::ZERO, None)
            .await;
        batch.events.into_iter().map(|e| e.kind).collect()
    }

    #[tokio::test]
    async fn without_credentials_a_send_goes_to_the_agent_that_listens() {
        use crate::session::RestStatus;

        let repo = fixture().await;
        let state = held_on_gerrit(&repo, RestStatus::Anonymous).await;
        let server = app(state.clone());
        let id = staged(&server).await;

        // No agent listens: Send says why, as it did before.
        let (code, body) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;
        assert_ne!(code, StatusCode::OK);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Anonymous"),
            "{body}"
        );
        let (_, status) = json(server.clone(), get_with_cookie("/api/gerrit/status", TOKEN)).await;
        assert_eq!(status["send"], "none");
        assert_eq!(status["fallback"], true);

        let _agent = state.events.agent_waits();
        let (_, status) = json(server.clone(), get_with_cookie("/api/gerrit/status", TOKEN)).await;
        assert_eq!(status["send"], "agent");

        let (code, sent) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;
        assert_eq!(code, StatusCode::OK, "{sent}");
        assert_eq!(sent["handed"], serde_json::json!([id]));
        assert_eq!(sent["sent"], serde_json::json!([]));
        assert!(kinds(&state).await.contains(&Kind::Send));

        // The agent reads the drafts, ready for its tools of Gerrit.
        let (_, outbox) = json(
            server.clone(),
            get_with_cookie("/api/changes/I8f3ac21/gerrit/outbox", TOKEN),
        )
        .await;
        assert_eq!(outbox["change"], 12321);
        assert_eq!(outbox["project"], "myproject");
        let draft = &outbox["drafts"][0];
        assert_eq!(draft["id"], id.as_str());
        assert_eq!(draft["patchSet"], 1);
        assert_eq!(draft["revision"], repo.sha("HEAD").await.as_str());
        assert_eq!(draft["input"]["path"], "src/a.blk");
        assert_eq!(draft["input"]["line"], 2);
        assert_eq!(draft["input"]["message"], "Name it after what it does.");
        assert_eq!(draft["input"]["unresolved"], true);

        // Only a remark that the reader handed is taken.
        let (code, _) = json(
            server.clone(),
            post(
                "/api/changes/I8f3ac21/gerrit/sent",
                r#"{"id":"c-other","draft":"d0"}"#,
            ),
        )
        .await;
        assert_eq!(code, StatusCode::CONFLICT);

        // A refusal keeps it staged, and says why.
        let failed = format!(r#"{{"id":"{id}","error":"no such patch set"}}"#);
        json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/sent", &failed),
        )
        .await;
        let (_, status) = json(server.clone(), get_with_cookie("/api/gerrit/status", TOKEN)).await;
        assert_eq!(status["handed"][0]["error"], "no such patch set");
        let (_, outbox) = json(
            server.clone(),
            get_with_cookie("/api/changes/I8f3ac21/gerrit/outbox", TOKEN),
        )
        .await;
        assert_eq!(
            outbox["drafts"],
            serde_json::json!([]),
            "a refused remark waits for Send"
        );

        // Sent again, and created this time.
        json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;
        let done = format!(r#"{{"id":"{id}","draft":"d1"}}"#);
        let (code, _) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/sent", &done),
        )
        .await;
        assert_eq!(code, StatusCode::NO_CONTENT);

        let session = state.session.read().await;
        let stored = session.store.load("I8f3ac21", "").unwrap().comments;
        let gerrit = stored[0].gerrit.as_ref().unwrap();
        assert_eq!(gerrit.state, crate::store::model::Outbox::Sent);
        assert_eq!(gerrit.id.as_deref(), Some("d1"));
        assert!(session.handed().is_empty());
        assert!(kinds(&state).await.contains(&Kind::Sent));
    }

    // A Send of the series must reach a waiting agent in one wait: a wait
    // wakes on the first event.
    // Two threads, as the server runs: the wait wakes while the send goes on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_series_send_reaches_a_waiting_agent_in_one_batch() {
        use crate::session::RestStatus;

        let repo = build_repo(&[
            commit("first: start").file("src/a.blk", "one\ntwo\n"),
            commit("second: go on")
                .file("src/a.blk", "one\nTWO\n")
                .change_id("I8f3ac21"),
            commit("third: and on")
                .file("src/a.blk", "one\nTWO\nthree\n")
                .change_id("I9d4be32"),
        ])
        .await;
        let session = session_of(&repo, Options::new()).await;
        for (id, number, rev) in [("I8f3ac21", 12321, "HEAD~1"), ("I9d4be32", 12322, "HEAD")] {
            session
                .hold_gerrit(repo.on_gerrit(id, number, rev).await, Vec::new())
                .await;
        }
        session.hold_rest(RestStatus::Anonymous).await;
        let state = AppState::new(session, TOKEN.to_owned());
        let server = app(state.clone());
        for key in ["I8f3ac21", "I9d4be32"] {
            let (code, remark) = json(
                server.clone(),
                post(
                    &format!("/api/changes/{key}/comments"),
                    r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"endLine":2,
                        "body":"Name it.","gerrit":{}}"#,
                ),
            )
            .await;
            assert_eq!(code, StatusCode::CREATED, "{remark}");
        }

        let (_, start) = json(server.clone(), get_with_cookie("/api/events", TOKEN)).await;
        let next = start["next"].as_u64().unwrap();
        let wait = tokio::spawn(json(
            server.clone(),
            get_with_cookie(
                &format!("/api/events?after={next}&who=agent&wait=5000"),
                TOKEN,
            ),
        ));
        while !state.events.agent_listens() {
            tokio::task::yield_now().await;
        }

        let (code, sent) = json(server.clone(), post("/api/series/gerrit/send", "{}")).await;
        assert_eq!(code, StatusCode::OK, "{sent}");
        assert_eq!(sent["handed"].as_array().unwrap().len(), 2, "{sent}");

        let (_, batch) = wait.await.unwrap();
        let mut sends: Vec<&str> = batch["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "send")
            .filter_map(|e| e["key"].as_str())
            .collect();
        sends.sort_unstable();
        assert_eq!(sends, ["I8f3ac21", "I9d4be32"], "{batch}");
    }

    #[tokio::test]
    async fn a_series_send_hands_no_remark_the_agent_holds_unless_again() {
        use crate::session::RestStatus;

        let repo = build_repo(&[
            commit("first: start").file("src/a.blk", "one\ntwo\n"),
            commit("second: go on")
                .file("src/a.blk", "one\nTWO\n")
                .change_id("I8f3ac21"),
            commit("third: and on")
                .file("src/a.blk", "one\nTWO\nthree\n")
                .change_id("I9d4be32"),
        ])
        .await;
        let session = session_of(&repo, Options::new()).await;
        for (id, number, rev) in [("I8f3ac21", 12321, "HEAD~1"), ("I9d4be32", 12322, "HEAD")] {
            session
                .hold_gerrit(repo.on_gerrit(id, number, rev).await, Vec::new())
                .await;
        }
        session.hold_rest(RestStatus::Anonymous).await;
        let state = AppState::new(session, TOKEN.to_owned());
        let server = app(state.clone());
        let _agent = state.events.agent_waits();
        let mut ids = Vec::new();
        for key in ["I8f3ac21", "I9d4be32"] {
            let (_, remark) = json(
                server.clone(),
                post(
                    &format!("/api/changes/{key}/comments"),
                    r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"endLine":2,
                        "body":"Name it.","gerrit":{}}"#,
                ),
            )
            .await;
            ids.push(remark["id"].as_str().unwrap().to_owned());
        }
        json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;

        // A page that missed the first Send still counts both remarks.
        let both = format!(r#"{{"ids":["{}","{}"]}}"#, ids[0], ids[1]);
        let (_, sent) = json(server.clone(), post("/api/series/gerrit/send", &both)).await;
        assert_eq!(sent["handed"], serde_json::json!([ids[1]]), "{sent}");
        let (_, sent) = json(server.clone(), post("/api/series/gerrit/send", "{}")).await;
        assert_eq!(sent["handed"], serde_json::json!([]), "{sent}");

        // The reader hands it again, on purpose.
        let again = format!(r#"{{"ids":["{}"],"again":true}}"#, ids[0]);
        let (_, sent) = json(server.clone(), post("/api/series/gerrit/send", &again)).await;
        assert_eq!(sent["handed"], serde_json::json!([ids[0]]), "{sent}");
    }

    #[tokio::test]
    async fn with_credentials_a_send_takes_rest_even_when_an_agent_listens() {
        use crate::session::RestStatus;

        let repo = fixture().await;
        let state = held_on_gerrit(&repo, RestStatus::Ok).await;
        let server = app(state.clone());
        staged(&server).await;
        let _agent = state.events.agent_waits();

        let (_, status) = json(server.clone(), get_with_cookie("/api/gerrit/status", TOKEN)).await;
        assert_eq!(status["send"], "rest");
        assert_eq!(status["fallback"], false);

        // The test holds no REST client, so the send fails: on REST.
        let (code, body) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;
        assert_ne!(code, StatusCode::OK);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("REST is Ok in this test"),
            "{body}"
        );
        assert!(state.session.read().await.handed().is_empty());
        assert!(!kinds(&state).await.contains(&Kind::Send));
    }

    #[tokio::test]
    async fn the_agent_cannot_hand_itself_a_send_through_the_socket() {
        use crate::session::RestStatus;

        let repo = fixture().await;
        let state = held_on_gerrit(&repo, RestStatus::Anonymous).await;
        staged(&app(state.clone())).await;
        let _agent = state.events.agent_waits();

        let (code, _) = json(
            on_socket(app(state.clone())),
            post("/api/changes/I8f3ac21/gerrit/send", "{}"),
        )
        .await;
        assert_eq!(code, StatusCode::FORBIDDEN);
        assert!(state.session.read().await.handed().is_empty());
    }

    #[tokio::test]
    async fn a_comment_is_deleted_on_its_own() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (_, first) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;
        let id = first["id"].as_str().unwrap().to_owned();

        let (status, body) = json(
            server.clone(),
            send(
                "DELETE",
                &format!("/api/changes/I8f3ac21/comments/{id}"),
                "",
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["deleted"], 1);

        let (_, left) = json(
            server,
            get_with_cookie("/api/changes/I8f3ac21/comments", TOKEN),
        )
        .await;
        assert!(left["comments"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn the_series_carries_the_comment_counts() {
        let repo = fixture().await;
        let server = server(&repo).await;

        json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;

        // A new session reads the store again, the way a restart would.
        let session = session_of(&repo, Options::new()).await;
        let fresh = app(AppState::new(session, TOKEN.to_owned()));
        let (_, body) = json(fresh, get_with_cookie("/api/session", TOKEN)).await;

        let change = &body["series"]["changes"][0];
        assert_eq!(change["key"], "I8f3ac21");
        assert_eq!(change["commentCount"], 1);
    }

    #[tokio::test]
    async fn an_amend_keeps_the_comments() {
        let repo = fixture().await;
        let server = server(&repo).await;

        json(server, post("/api/changes/I8f3ac21/comments", LINE_COMMENT)).await;
        let before = repo.sha("HEAD").await;

        std::fs::write(repo.path().join("src/a.blk"), "one\nTHREE\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;
        assert_ne!(
            repo.sha("HEAD").await,
            before,
            "the amend makes a new commit"
        );

        let session = session_of(&repo, Options::new()).await;
        let after = app(AppState::new(session, TOKEN.to_owned()));
        let (status, body) = json(
            after,
            get_with_cookie("/api/changes/I8f3ac21/comments", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["comments"][0]["body"], "this reads wrong",
            "the Change-Id is the key, so the amend keeps the review"
        );
    }

    #[tokio::test]
    async fn a_prev_commit_becomes_an_older_patch_set() {
        let repo = build_repo(&[
            commit("base").file("a.txt", "0\n"),
            commit("work: do a thing")
                .file("a.txt", "one\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        std::fs::write(repo.path().join("a.txt"), "two\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        let mut opts = Options::new();
        opts.prevs = vec![first.clone()];
        let server = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));

        let (status, sets) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iwork/patchsets", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(sets["gerrit"].is_null(), "no server was asked");
        let sets = sets["sets"].as_array().unwrap();
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0]["number"], 1);
        assert_eq!(sets[0]["origin"], "prev");
        assert_eq!(sets[0]["available"], true);
        assert_eq!(sets[1]["origin"], "local");

        // The series pane says how many versions the change has.
        let (_, session) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(session["series"]["changes"][0]["patchSetCount"], 2);

        // Patch set 1 against its own parent shows the first version.
        let (_, one) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iwork/diff?file=a.txt&ps=1", TOKEN),
        )
        .await;
        let added: Vec<_> = one["hunks"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "add")
            .map(|r| r["text"].as_str().unwrap())
            .collect();
        assert_eq!(added, ["one"]);

        // Patch set 2 read against patch set 1 shows only what the amend did.
        let (status, between) = json(
            server,
            get_with_cookie("/api/changes/Iwork/diff?file=a.txt&ps=2&base=ps:1", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let rows = between["hunks"][0]["rows"].as_array().unwrap();
        let texts: Vec<_> = rows
            .iter()
            .map(|r| (r["kind"].as_str().unwrap(), r["text"].as_str().unwrap()))
            .collect();
        assert_eq!(texts, [("remove", "one"), ("add", "two")]);
    }

    #[tokio::test]
    async fn a_comment_follows_its_line_into_the_next_patch_set() {
        let repo = build_repo(&[
            commit("base").file("a.txt", "0\n"),
            commit("work")
                .file("a.txt", "alpha\nbeta\ngamma\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        let mut opts = Options::new();
        opts.prevs = vec![first.clone()];
        let server = app(AppState::new(
            session_of(&repo, opts.clone()).await,
            TOKEN.to_owned(),
        ));

        // A comment on "beta", which is line 2 in the first version.
        json(
            server,
            post(
                "/api/changes/Iwork/comments",
                r#"{"scope":"line","file":"a.txt","side":"new","startLine":2,"body":"why beta"}"#,
            ),
        )
        .await;

        // The amend pushes two lines above it, so beta becomes line 4.
        std::fs::write(
            repo.path().join("a.txt"),
            "new\nlines\nalpha\nbeta\ngamma\n",
        )
        .unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        let fresh = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let (status, body) = json(
            fresh,
            get_with_cookie("/api/changes/Iwork/comments?ps=2", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let placed = &body["placed"][0];
        assert_eq!(placed["line"], 4, "the comment follows the line it was on");
        assert_eq!(placed["moved"], true);
        assert_eq!(placed["lost"], false);
    }

    #[tokio::test]
    async fn a_comment_on_a_removed_line_follows_the_base_of_the_patch_set() {
        // The remark speaks of a line the change deletes, so it lives on the
        // base. A rebase moves that line, and the remark must follow it
        // there, not stay on the number it was written on.
        let repo = build_repo(&[
            commit("base one").file("a.txt", "alpha\nbeta\ngamma\n"),
            commit("work: drop beta")
                .file("a.txt", "alpha\ngamma\n")
                .change_id("Iremove"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        let server = app(AppState::new(
            session_of(&repo, Options::new()).await,
            TOKEN.to_owned(),
        ));
        let (status, comment) = json(
            server,
            post(
                "/api/changes/Iremove/comments",
                r#"{"scope":"line","file":"a.txt","side":"old","startLine":2,"body":"beta mattered"}"#,
            ),
        )
        .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(comment["anchor"]["side"], "old");

        // The same change on a base that put two lines above beta.
        repo.git(&["switch", "--quiet", "--detach", "HEAD~1"]).await;
        std::fs::write(
            repo.path().join("a.txt"),
            "extra\nlines\nalpha\nbeta\ngamma\n",
        )
        .unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "-m", "base two: two lines above"])
            .await;
        repo.git(&["cherry-pick", &first]).await;

        let mut opts = Options::new();
        opts.prevs = vec![first];
        let fresh = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let (status, body) = json(
            fresh,
            get_with_cookie("/api/changes/Iremove/comments?ps=2", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let placed = &body["placed"][0];
        assert_eq!(placed["line"], 4, "beta sits two lines lower on this base");
        assert_eq!(placed["moved"], true);
        assert_eq!(placed["lost"], false);
    }

    #[tokio::test]
    async fn a_comment_whose_line_is_gone_is_kept_and_marked() {
        let repo = build_repo(&[
            commit("base").file("a.txt", "0\n"),
            commit("work")
                .file("a.txt", "alpha\nbeta\ngamma\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;
        let mut opts = Options::new();
        opts.prevs = vec![first];
        let server = app(AppState::new(
            session_of(&repo, opts.clone()).await,
            TOKEN.to_owned(),
        ));

        json(
            server,
            post(
                "/api/changes/Iwork/comments",
                r#"{"scope":"line","file":"a.txt","side":"new","startLine":2,"body":"why beta"}"#,
            ),
        )
        .await;

        std::fs::write(repo.path().join("a.txt"), "alpha\ngamma\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        let fresh = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));
        let (_, body) = json(
            fresh,
            get_with_cookie("/api/changes/Iwork/comments?ps=2", TOKEN),
        )
        .await;

        assert_eq!(body["placed"][0]["lost"], true);
        assert_eq!(
            body["comments"][0]["body"], "why beta",
            "a comment is never dropped, only marked"
        );
    }

    #[tokio::test]
    async fn a_second_round_finds_the_version_that_was_reviewed() {
        // Round one: read the change, write two remarks on it.
        let repo = build_repo(&[
            commit("base").file("a.txt", "0\n"),
            commit("work")
                .file("a.txt", "alpha\nbeta\ngamma\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        for line in [2, 3] {
            json(
                server(&repo).await,
                post(
                    "/api/changes/Iwork/comments",
                    &format!(
                        r#"{{"scope":"line","file":"a.txt","side":"new","startLine":{line},"body":"about {line}"}}"#
                    ),
                ),
            )
            .await;
        }

        // An agent answers the first remark and leaves the second alone.
        std::fs::write(repo.path().join("a.txt"), "alpha\nBETA IS FIXED\ngamma\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        // Round two, with no `--prev`: the store remembers the version.
        let (status, sets) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/Iwork/patchsets", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let list = sets["sets"].as_array().unwrap();
        assert_eq!(list.len(), 2, "the version that was reviewed is offered");
        assert_eq!(list[0]["commit"], first);
        assert_eq!(list[0]["origin"], "prev");
        assert_eq!(list[1]["commit"], repo.sha("HEAD").await);

        let (_, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/Iwork/comments", TOKEN),
        )
        .await;
        let placed = body["placed"].as_array().unwrap();
        let about2 = &placed[0];
        let about3 = &placed[1];

        assert_eq!(about2["lost"], true, "the line it spoke of is gone");
        assert_eq!(about3["lost"], false, "that line was not touched");
        assert_eq!(about3["line"], 3);

        // Both were written on the version before this one, which is what
        // makes them previous remarks: they are not counted and not
        // exported. See `design.md` 5.4.
        assert_eq!(body["comments"][0]["commit"], first);
        assert_eq!(body["comments"][1]["commit"], first);
    }

    #[tokio::test]
    async fn a_migrated_thread_stands_on_its_old_version_as_it_was() {
        let repo = build_repo(&[
            commit("base").file("base.txt", "0\n"),
            commit("work: no Change-Id here").file("a.txt", "one\ntwo\n"),
        ])
        .await;
        let before = repo.sha("HEAD").await;
        let old_key = format!("sha-{before}");
        let (_, remark) = json(
            server(&repo).await,
            post(
                &format!("/api/changes/{old_key}/comments"),
                r#"{"scope":"line","file":"a.txt","side":"new","startLine":2,"body":"why two"}"#,
            ),
        )
        .await;
        let id = remark["id"].as_str().unwrap().to_owned();
        json(
            server(&repo).await,
            post(
                &format!("/api/changes/{old_key}/comments"),
                &format!(r#"{{"scope":"line","parent":"{id}","body":"then"}}"#),
            ),
        )
        .await;

        std::fs::write(repo.path().join("a.txt"), "zero\none\ntwo\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;
        let after = repo.sha("HEAD").await;
        let new_key = format!("sha-{after}");
        let (status, _) = json(
            server(&repo).await,
            post("/api/migrate", &format!(r#"{{"from":"{before}"}}"#)),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        json(
            server(&repo).await,
            post(
                &format!("/api/changes/{new_key}/comments"),
                &format!(r#"{{"scope":"line","parent":"{id}","body":"later","author":"agent"}}"#),
            ),
        )
        .await;

        // The old version: the thread as it stood there, on its old line.
        let (_, old) = json(
            server(&repo).await,
            get_with_cookie(&format!("/api/changes/{new_key}/comments?ps=1"), TOKEN),
        )
        .await;
        let copy_id = format!("{id}@{}", &before[..12]);
        let copies: Vec<&serde_json::Value> = old["comments"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["id"].as_str().unwrap().contains('@'))
            .collect();
        assert_eq!(copies.len(), 2, "the remark and the reply written there");
        assert_eq!(copies[0]["id"], copy_id);
        assert_eq!(copies[0]["commit"], before);
        assert_eq!(copies[0]["anchor"]["startLine"], 2);
        assert_eq!(copies[1]["body"], "then");
        assert_eq!(copies[1]["parent"], copy_id);
        assert_eq!(old["moved"][&copy_id]["id"], id);
        assert_eq!(old["moved"][&copy_id]["commit"], after);
        let placed = old["placed"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == copy_id)
            .unwrap();
        assert_eq!(placed["line"], 2);

        // The new version: the thread alone, on its new line, and no copy.
        let (_, new) = json(
            server(&repo).await,
            get_with_cookie(&format!("/api/changes/{new_key}/comments"), TOKEN),
        )
        .await;
        let ids: Vec<&str> = new["comments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        assert!(ids.iter().all(|id| !id.contains('@')), "{ids:?}");
        assert_eq!(new["moved"], serde_json::json!({}));

        // And nothing of it is counted or exported twice.
        let (_, body) = json(server(&repo).await, get_with_cookie("/api/session", TOKEN)).await;
        let change = body["series"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == new_key)
            .unwrap();
        assert_eq!(change["commentCount"], 1);
    }

    #[tokio::test]
    async fn a_change_with_no_change_id_finds_its_earlier_version() {
        // No Change-Id, so the key follows the sha and an amend files the
        // next round under a new name. The reflog still has the old commit.
        let repo = build_repo(&[
            commit("base").file("base.txt", "0\n"),
            commit("work: no Change-Id here").file("a.txt", "one\ntwo\n"),
        ])
        .await;
        let before = repo.sha("HEAD").await;

        json(
            server(&repo).await,
            post(
                &format!("/api/changes/sha-{before}/comments"),
                r#"{"scope":"line","file":"a.txt","side":"new","startLine":2,"body":"why two"}"#,
            ),
        )
        .await;

        std::fs::write(repo.path().join("a.txt"), "one\nTWO\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;
        let after = repo.sha("HEAD").await;

        // The version before the amend is a patch set, with nobody naming it.
        let (status, sets) = json(
            server(&repo).await,
            get_with_cookie(&format!("/api/changes/sha-{after}/patchsets"), TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let list = sets["sets"].as_array().unwrap();
        assert_eq!(list.len(), 2, "the reflog holds the version before it");
        assert_eq!(list[0]["commit"], before);

        // And the remark written on it is read as a remark of this change,
        // under the version it belongs to. The store moved nothing.
        let (_, pane) = json(server(&repo).await, get_with_cookie("/api/comments", TOKEN)).await;
        let change = &pane[0];

        assert_eq!(change["key"], format!("sha-{after}"));
        assert_eq!(change["comments"][0]["body"], "why two");
        assert_eq!(change["comments"][0]["commit"], before);
        assert_eq!(change["versions"][0]["commit"], before);

        // It belongs to a round that is over, so it is counted nowhere.
        let (_, body) = json(server(&repo).await, get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(body["series"]["changes"][0]["commentCount"], 0);
    }

    #[tokio::test]
    async fn a_remark_written_on_this_version_names_it() {
        let repo = fixture().await;
        let app = server(&repo).await;

        json(app, post("/api/changes/I8f3ac21/comments", LINE_COMMENT)).await;

        let (_, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/comments", TOKEN),
        )
        .await;

        assert_eq!(body["placed"][0]["lost"], false);
        assert_eq!(
            body["comments"][0]["commit"],
            repo.sha("HEAD").await,
            "a remark says which version it was written on"
        );
    }

    #[tokio::test]
    async fn the_lines_route_reads_the_context_the_diff_left_out() {
        let long: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let repo = build_repo(&[
            commit("base").file("a.txt", &long),
            commit("touch one line")
                .file("a.txt", &long.replace("line 20\n", "LINE TWENTY\n"))
                .change_id("Icontext"),
        ])
        .await;
        let server = server(&repo).await;

        // The diff carries a few lines around line 20 and nothing else.
        let (_, diff) = json(
            server.clone(),
            get_with_cookie("/api/changes/Icontext/diff?file=a.txt", TOKEN),
        )
        .await;
        assert_eq!(diff["lineCount"], 30, "the interface needs the length");
        let first = diff["hunks"][0]["rows"][0]["newLine"].as_u64().unwrap();
        assert!(first > 5, "the file starts well above the hunk");

        let (status, rows) = json(
            server.clone(),
            get_with_cookie("/api/changes/Icontext/lines?file=a.txt&from=1&to=4", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["newLine"], 1);
        assert_eq!(rows[0]["text"], "line 1");
        assert_eq!(rows[3]["text"], "line 4");
        assert_eq!(rows[0]["kind"], "context");

        // Past the end of the file is a short answer, not a failure.
        let (_, tail) = json(
            server.clone(),
            get_with_cookie(
                "/api/changes/Icontext/lines?file=a.txt&from=28&to=99",
                TOKEN,
            ),
        )
        .await;
        assert_eq!(tail.as_array().unwrap().len(), 3);

        let (status, _) = json(
            server,
            get_with_cookie("/api/changes/Icontext/lines?file=a.txt&from=9&to=1", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// The reader clicks "open the whole gap" on a long file. It used to be
    /// a 400, because the route refused a run longer than its cap, and the
    /// interface showed nothing at all. See issue 20.
    #[tokio::test]
    async fn a_long_run_is_answered_whole_and_without_colors() {
        let long: String = (1..=2500).map(|i| format!("int a{i};\n")).collect();
        let repo = build_repo(&[
            commit("base").file("src/a.blk", &long),
            commit("touch the end")
                .file("src/a.blk", &long.replace("int a2500;\n", "int z;\n"))
                .change_id("Ilong"),
        ])
        .await;
        let server = server(&repo).await;

        let (status, rows) = json(
            server.clone(),
            get_with_cookie(
                "/api/changes/Ilong/lines?file=src/a.blk&from=1&to=2400",
                TOKEN,
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 2400, "the whole run, not a refusal");
        assert!(
            rows.iter().all(|row| row["tokens"].is_null()),
            "a long run leaves the syntax spans out"
        );

        // The same file, read a piece at a time, keeps its colors.
        let (_, few) = json(
            server,
            get_with_cookie(
                "/api/changes/Ilong/lines?file=src/a.blk&from=1&to=10",
                TOKEN,
            ),
        )
        .await;
        let few = few.as_array().unwrap();
        assert_eq!(few.len(), 10);
        assert!(
            few.iter().any(|row| !row["tokens"].is_null()),
            "a short run is colored the way it always was"
        );
    }

    #[tokio::test]
    async fn a_markdown_file_is_rendered_on_request() {
        let repo = build_repo(&[
            commit("base").file("src/a.c", "int a;\n"),
            commit("write the guide")
                .file("docs/guide.md", "# Guide\n\nRead <this>.\n")
                .change_id("Idoc"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, diff) = json(
            server.clone(),
            get_with_cookie("/api/changes/Idoc/diff?file=docs/guide.md", TOKEN),
        )
        .await;
        assert_eq!(diff["rendered"], true, "the page offers the button");

        let (status, body) = json(
            server.clone(),
            get_with_cookie("/api/changes/Idoc/rendered?file=docs/guide.md", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["html"],
            "<h1 data-lines=\"1-1\" data-change=\"add\">Guide</h1>\
             <p data-lines=\"3-3\" data-change=\"add\">Read &lt;this&gt;.</p>"
        );

        let (status, _) = json(
            server.clone(),
            get_with_cookie("/api/changes/Idoc/rendered?file=src/a.c", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "C is not rendered");

        let (status, _) = json(
            server,
            get_with_cookie("/api/changes/Idoc/rendered?file=gone.md", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_image_of_the_tree_is_served_from_the_object_database() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";
        let repo = build_repo(&[
            commit("base").file("src/a.c", "int a;\n"),
            commit("draw the flow")
                .file("docs/flow.svg", svg)
                .file("docs/guide.md", "![The flow](flow.svg)\n")
                .change_id("Iimg"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, page) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iimg/rendered?file=docs/guide.md", TOKEN),
        )
        .await;
        assert!(
            page["html"]
                .as_str()
                .unwrap()
                .contains("data-path=\"docs/flow.svg\""),
            "the page names the image by its path in the tree"
        );

        let response = server
            .clone()
            .oneshot(get_with_cookie(
                "/api/changes/Iimg/blob?path=docs/flow.svg",
                TOKEN,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers[header::CONTENT_TYPE], "image/svg+xml");
        assert_eq!(headers[header::CONTENT_SECURITY_POLICY], "sandbox");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        assert_eq!(&bytes[..], svg.as_bytes());

        for (uri, status) in [
            (
                "/api/changes/Iimg/blob?path=src/a.c",
                StatusCode::BAD_REQUEST,
            ),
            (
                "/api/changes/Iimg/blob?path=../a.png",
                StatusCode::BAD_REQUEST,
            ),
            (
                "/api/changes/Iimg/blob?path=docs/gone.png",
                StatusCode::NOT_FOUND,
            ),
        ] {
            let (got, _) = json(server.clone(), get_with_cookie(uri, TOKEN)).await;
            assert_eq!(got, status, "{uri}");
        }
    }

    #[tokio::test]
    async fn both_sides_of_a_changed_image_are_served() {
        let repo = build_repo(&[
            commit("base").file("docs/b.png", "\0old"),
            commit("redraw the icons")
                .file("docs/a.png", "\0added")
                .file("docs/b.png", "\0new")
                .change_id("Ipng"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, files) = json(
            server.clone(),
            get_with_cookie("/api/changes/Ipng/files", TOKEN),
        )
        .await;
        let b = files
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == "docs/b.png")
            .unwrap();
        assert_eq!(b["binary"], true);
        assert_eq!(b["preview"], "image", "{b}");

        for (uri, status, body) in [
            ("path=docs/b.png", StatusCode::OK, "\0new"),
            ("path=docs/b.png&side=new", StatusCode::OK, "\0new"),
            ("path=docs/b.png&side=old", StatusCode::OK, "\0old"),
            (
                "path=docs/b.png&side=old&base=parent",
                StatusCode::OK,
                "\0old",
            ),
            ("path=docs/a.png&side=old", StatusCode::NOT_FOUND, ""),
            ("path=docs/b.png&side=left", StatusCode::BAD_REQUEST, ""),
        ] {
            let response = server
                .clone()
                .oneshot(get_with_cookie(
                    &format!("/api/changes/Ipng/blob?{uri}"),
                    TOKEN,
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri}");
            if status == StatusCode::OK {
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                assert_eq!(&bytes[..], body.as_bytes(), "{uri}");
            }
        }
    }

    #[tokio::test]
    async fn an_html_page_is_served_with_no_script_and_no_network() {
        let page = "<p>Hello</p><script>alert(1)</script>\n";
        let repo = build_repo(&[
            commit("base").file("src/a.c", "int a;\n"),
            commit("write the page")
                .file("docs/index.html", page)
                .change_id("Ihtml"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, files) = json(
            server.clone(),
            get_with_cookie("/api/changes/Ihtml/files", TOKEN),
        )
        .await;
        assert!(
            files
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path"] == "docs/index.html" && f["preview"] == "page"),
            "{files}"
        );

        let response = server
            .oneshot(get_with_cookie(
                "/api/changes/Ihtml/blob?path=docs/index.html",
                TOKEN,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers[header::CONTENT_TYPE], "text/html");
        let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(policy.starts_with("sandbox;"), "{policy}");
        assert!(policy.contains("default-src 'none'"), "{policy}");
        assert!(!policy.contains("script-src"), "{policy}");
    }

    #[tokio::test]
    async fn an_asciidoc_file_is_rendered_on_request() {
        let repo = build_repo(&[
            commit("base").file("docs/guide.adoc", "= Guide\n\nOld text.\n"),
            commit("write the guide")
                .file(
                    "docs/guide.adoc",
                    "= Guide\n\nNew text.\n\n++++\n<script>alert(1)</script>\n++++\n",
                )
                .change_id("Iadoc"),
        ])
        .await;
        let server = server(&repo).await;

        let (_, diff) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iadoc/diff?file=docs/guide.adoc", TOKEN),
        )
        .await;
        assert_eq!(diff["rendered"], true, "the page offers the button");

        let (status, body) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iadoc/rendered?file=docs/guide.adoc", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let html = body["html"].as_str().unwrap();
        assert!(
            html.contains("data-lines=\"3-3\" data-change=\"modify\" data-old=\"3-3\">"),
            "{html}"
        );
        assert!(!html.contains("<script"), "{html}");
    }

    #[tokio::test]
    async fn a_file_that_is_not_markdown_offers_no_rendered_view() {
        let repo = build_repo(&[
            commit("base").file("src/a.c", "int a;\n"),
            commit("touch").file("src/a.c", "int b;\n").change_id("Ic"),
        ])
        .await;

        let (_, diff) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/Ic/diff?file=src/a.c", TOKEN),
        )
        .await;

        assert!(diff["rendered"].is_null(), "the field is left out");
    }

    #[tokio::test]
    async fn two_changes_never_answer_to_one_key() {
        // The same trailer twice, which a cherry-pick or a bad rebase makes.
        let repo = build_repo(&[
            commit("first: a thing")
                .file("a.txt", "1\n")
                .change_id("Isame"),
            commit("second: the same trailer")
                .file("b.txt", "2\n")
                .change_id("Isame"),
        ])
        .await;
        let server = server(&repo).await;
        let (_, body) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;

        let changes = body["series"]["changes"].as_array().unwrap();
        let keys: Vec<_> = changes.iter().map(|c| c["key"].as_str().unwrap()).collect();
        assert_eq!(keys.len(), 2);
        assert_ne!(keys[0], keys[1], "one key would open two changes at once");
        assert!(
            keys.iter().any(|k| k.starts_with("sha-")),
            "the later one falls back to its hash: {keys:?}"
        );

        // And each one answers with its own file.
        for (key, file) in keys.iter().zip(["b.txt", "a.txt"]) {
            let (status, files) = json(
                server.clone(),
                get_with_cookie(&format!("/api/changes/{key}/files"), TOKEN),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(tree_paths(&files), [file]);
        }
    }

    #[tokio::test]
    async fn comparing_two_versions_leaves_the_rebase_out() {
        // A change on one base, then the same change on a base that moved a
        // dozen other files. Reading version 1 against version 2 must show
        // the work, not the rebase.
        let repo = build_repo(&[
            commit("base one").file("keep.txt", "0\n"),
            commit("work: the change")
                .file("mine.txt", "first try\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        repo.git(&["switch", "--quiet", "--detach", "HEAD~1"]).await;
        for name in ["a", "b", "c"] {
            std::fs::write(repo.path().join(format!("{name}.txt")), "new base\n").unwrap();
        }
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "-m", "base two: a dozen other files"])
            .await;
        repo.git(&["cherry-pick", &first]).await;
        std::fs::write(repo.path().join("mine.txt"), "second try\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        let mut opts = Options::new();
        opts.prevs = vec![first];
        let server = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));

        let (status, files) = json(
            server,
            get_with_cookie("/api/changes/Iwork/files?ps=2&base=ps:1", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            tree_paths(&files),
            ["mine.txt"],
            "the rebase brought a.txt, b.txt and c.txt"
        );
    }

    #[tokio::test]
    async fn the_rows_that_the_rebase_brought_are_marked_and_not_counted() {
        // Ten lines, `1` to `10`, with some of them replaced.
        let ten = |changes: &[(usize, &str)]| -> String {
            (1..=10)
                .map(|n| match changes.iter().find(|(at, _)| *at == n) {
                    Some((_, text)) => format!("{text}\n"),
                    None => format!("{n}\n"),
                })
                .collect()
        };
        // Both versions change line 2 of both files. The rebase changes line
        // 8 of both, and the second version also changes line 5 of a.txt.
        let repo = build_repo(&[
            commit("base")
                .file("a.txt", &ten(&[]))
                .file("b.txt", &ten(&[])),
            commit("work: the change")
                .file("a.txt", &ten(&[(2, "two")]))
                .file("b.txt", &ten(&[(2, "two")]))
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;
        repo.git(&["switch", "--quiet", "--detach", "HEAD~1"]).await;
        repo.add(
            &commit("upstream")
                .file("a.txt", &ten(&[(8, "eight")]))
                .file("b.txt", &ten(&[(8, "eight")])),
        )
        .await;
        repo.add(
            &commit("work: the change")
                .file("a.txt", &ten(&[(2, "two"), (5, "five"), (8, "eight")]))
                .file("b.txt", &ten(&[(2, "two"), (8, "eight")]))
                .change_id("Iwork"),
        )
        .await;

        let mut opts = Options::new();
        opts.prevs = vec![first];
        let server = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));

        let (_, files) = json(
            server.clone(),
            get_with_cookie("/api/changes/Iwork/files?ps=2&base=ps:1", TOKEN),
        )
        .await;
        assert_eq!(
            tree_paths(&files),
            ["a.txt"],
            "b.txt holds nothing that the rebase did not bring"
        );
        let a = &files.as_array().unwrap()[1];
        assert_eq!((&a["added"], &a["removed"]), (&1.into(), &1.into()));

        let (status, diff) = json(
            server,
            get_with_cookie("/api/changes/Iwork/diff?file=a.txt&ps=2&base=ps:1", TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!((&diff["added"], &diff["removed"]), (&1.into(), &1.into()));
        let changed: Vec<_> = diff["hunks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|hunk| hunk["rows"].as_array().unwrap())
            .filter(|row| row["kind"] != "context")
            .map(|row| (row["text"].as_str().unwrap(), row["rebase"] == true))
            .collect();
        assert_eq!(
            changed,
            [("5", false), ("five", false), ("8", true), ("eight", true)]
        );
    }

    #[tokio::test]
    async fn the_commit_message_is_a_file_of_the_change() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/diff?file=/COMMIT_MSG", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["path"], "/COMMIT_MSG");
        assert_eq!(body["status"], "added", "the parent carries another one");
        assert_eq!(body["hunks"][0]["rows"][0]["text"], "second: go on");
        assert_eq!(body["hunks"][0]["rows"][0]["kind"], "add");
    }

    #[tokio::test]
    async fn the_message_of_one_version_reads_against_the_other() {
        let repo = build_repo(&[
            commit("base").file("keep.txt", "0\n"),
            commit("work: the old subject")
                .file("mine.txt", "one\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;
        repo.git(&[
            "commit",
            "--amend",
            "--quiet",
            "-m",
            "work: the new subject\n\nChange-Id: Iwork\n",
        ])
        .await;

        let mut opts = Options::new();
        opts.prevs = vec![first];
        let server = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));

        let (status, body) = json(
            server,
            get_with_cookie(
                "/api/changes/Iwork/diff?ps=2&base=ps:1&file=/COMMIT_MSG",
                TOKEN,
            ),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "modified");
        let rows = body["hunks"][0]["rows"].as_array().unwrap();
        let kinds: Vec<_> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
        assert!(kinds.contains(&"remove") && kinds.contains(&"add"));
    }

    #[tokio::test]
    async fn a_comment_on_the_message_follows_it_to_the_next_version() {
        let repo = build_repo(&[
            commit("base").file("keep.txt", "0\n"),
            commit("work: a subject")
                .body("The reason it is done.")
                .file("mine.txt", "one\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        let mut opts = Options::new();
        opts.prevs = vec![first.clone()];
        let root = repo.path().join(".qreview-test");
        let comment = serde_json::json!({
            "scope": "line",
            "file": "/COMMIT_MSG",
            "startLine": 3,
            "side": "new",
            "body": "Say why, not what.",
        });

        // The comment is written against the first version.
        let session = Session::with(
            repo.path(),
            &Options {
                gerrit: false,
                ..opts.clone()
            },
            Languages::new(),
            std::sync::Arc::new(crate::highlight::Highlighter::new()),
            Some(crate::store::Store::at(root.as_path())),
        )
        .await
        .unwrap();
        let server = app(AppState::new(session, TOKEN.to_owned()));
        let request = Request::builder()
            .method("POST")
            .uri("/api/changes/Iwork/comments")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(comment.to_string()))
            .unwrap();
        let (status, _) = json(server, request).await;
        assert_eq!(status, StatusCode::CREATED);

        // The subject is amended. The line the comment sits on did not move.
        repo.git(&[
            "commit",
            "--amend",
            "--quiet",
            "-m",
            "work: a better subject\n\nThe reason it is done.\n\nChange-Id: Iwork\n",
        ])
        .await;

        let session = Session::with(
            repo.path(),
            &Options {
                gerrit: false,
                ..opts
            },
            Languages::new(),
            std::sync::Arc::new(crate::highlight::Highlighter::new()),
            Some(crate::store::Store::at(root.as_path())),
        )
        .await
        .unwrap();
        let (status, body) = json(
            app(AppState::new(session, TOKEN.to_owned())),
            get_with_cookie("/api/changes/Iwork/comments", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let placed = &body["placed"][0];
        assert_eq!(placed["line"], 3, "the comment is still on its line");
        assert_eq!(placed["lost"], false);
    }

    #[tokio::test]
    async fn a_remark_of_the_version_read_against_stands_on_the_left() {
        let repo = build_repo(&[
            commit("base").file("keep.txt", "0\n"),
            commit("work")
                .file("a.txt", "one\ntwo\nthree\n")
                .change_id("Iwork"),
        ])
        .await;
        let first = repo.sha("HEAD").await;

        let mut opts = Options::new();
        opts.gerrit = false;
        opts.prevs = vec![first.clone()];
        let root = repo.path().join(".qreview-test");
        let session = |opts: Options| {
            let root = root.clone();
            let path = repo.path().to_owned();
            async move {
                Session::with(
                    &path,
                    &opts,
                    Languages::new(),
                    std::sync::Arc::new(crate::highlight::Highlighter::new()),
                    Some(crate::store::Store::at(root.as_path())),
                )
                .await
                .unwrap()
            }
        };

        // The remark is written on the first version, on line 2.
        let comment = serde_json::json!({
            "scope": "line",
            "file": "a.txt",
            "startLine": 2,
            "side": "new",
            "body": "Can two be nullable?",
        });
        let request = Request::builder()
            .method("POST")
            .uri("/api/changes/Iwork/comments")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(comment.to_string()))
            .unwrap();
        let server = app(AppState::new(session(opts.clone()).await, TOKEN.to_owned()));
        let (status, _) = json(server, request).await;
        assert_eq!(status, StatusCode::CREATED);

        // The second version puts two lines above it.
        std::fs::write(repo.path().join("a.txt"), "zero\nhalf\none\ntwo\nthree\n").unwrap();
        repo.git(&["commit", "--amend", "--quiet", "--all", "--no-edit"])
            .await;

        let (status, body) = json(
            app(AppState::new(session(opts).await, TOKEN.to_owned())),
            get_with_cookie("/api/changes/Iwork/comments?ps=2&base=ps:1", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let placed = &body["placed"][0];
        assert_eq!(
            placed["side"], "old",
            "the first version is the left column"
        );
        assert_eq!(
            placed["line"], 2,
            "the remark is on the line it was written on"
        );
        assert_eq!(placed["moved"], false);
        assert_eq!(placed["lost"], false);
    }

    #[tokio::test]
    async fn an_empty_address_asks_nobody() {
        let repo = fixture().await;
        let session = session_of(&repo, Options::new()).await;
        // The default is the home of the project, and no test talks to it.
        let mut config = crate::config::Config::default();
        config.update.url = Some(String::new());
        let state =
            AppState::new(session, TOKEN.to_owned()).with_config(config, repo.path().to_path_buf());

        let (status, body) = json(app(state), get_with_cookie("/api/update", TOKEN)).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["latest"], serde_json::Value::Null);
        assert_eq!(body["newer"], false);
    }

    #[tokio::test]
    async fn an_address_that_answers_nothing_is_not_an_error() {
        let repo = fixture().await;
        let session = session_of(&repo, Options::new()).await;
        let mut config = crate::config::Config::default();
        // A port nothing listens on. curl fails, and the reader is not told.
        config.update.url = Some("http://127.0.0.1:1/latest".to_owned());
        let state =
            AppState::new(session, TOKEN.to_owned()).with_config(config, repo.path().to_path_buf());

        let (status, body) = json(app(state), get_with_cookie("/api/update", TOKEN)).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["latest"], serde_json::Value::Null);
        assert_eq!(body["newer"], false);
    }

    #[tokio::test]
    async fn the_session_answers_with_every_comment_it_holds() {
        let repo = fixture().await;
        let server = server(&repo).await;

        for (line, body) in [(2, "The second line."), (1, "The first line.")] {
            let comment = serde_json::json!({
                "scope": "line",
                "file": "src/a.blk",
                "side": "new",
                "startLine": line,
                "body": body,
            });
            let request = Request::builder()
                .method("POST")
                .uri("/api/changes/I8f3ac21/comments")
                .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(comment.to_string()))
                .unwrap();
            let (status, _) = json(server.clone(), request).await;
            assert_eq!(status, StatusCode::CREATED);
        }

        let (status, body) = json(server.clone(), get_with_cookie("/api/comments", TOKEN)).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body[0]["key"], "I8f3ac21");
        assert_eq!(body[0]["subject"], "second: go on");
        // The order of the export, not the order they were written in.
        assert_eq!(body[0]["comments"][0]["body"], "The first line.");
        assert_eq!(body[0]["comments"][1]["body"], "The second line.");

        // The file list is unchanged by it: the counts per file are the
        // browser's business, out of this one answer.
        let (_, files) = json(
            server,
            get_with_cookie("/api/changes/I8f3ac21/files", TOKEN),
        )
        .await;
        assert_eq!(files[0]["path"], "/COMMIT_MSG");
        assert_eq!(files[1]["path"], "src/a.blk");
    }

    #[tokio::test]
    async fn a_comment_on_a_range_keeps_both_ends_and_the_characters() {
        let repo = fixture().await;
        let server = server(&repo).await;
        let body = serde_json::json!({
            "scope": "range",
            "file": "src/a.blk",
            "side": "new",
            "startLine": 1,
            "endLine": 2,
            "startChar": 1,
            "endChar": 3,
            "body": "These two lines belong together.",
        });
        let request = Request::builder()
            .method("POST")
            .uri("/api/changes/I8f3ac21/comments")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _) = json(server.clone(), request).await;
        assert_eq!(status, StatusCode::CREATED);

        let (status, read) = json(
            server,
            get_with_cookie("/api/changes/I8f3ac21/comments", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        let anchor = &read["comments"][0]["anchor"];
        assert_eq!(read["comments"][0]["scope"], "range");
        assert_eq!(anchor["startLine"], 1);
        assert_eq!(anchor["endLine"], 2);
        assert_eq!(anchor["startChar"], 1);
        assert_eq!(anchor["endChar"], 3);
        assert_eq!(read["placed"][0]["line"], 1);
        assert_eq!(read["placed"][0]["endLine"], 2);
    }

    #[tokio::test]
    async fn a_patch_set_that_does_not_exist_is_a_named_error() {
        let repo = fixture().await;
        let (status, body) = json(
            server(&repo).await,
            get_with_cookie("/api/changes/I8f3ac21/files?ps=7", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("patch set 7"),
            "{body}"
        );
    }

    #[tokio::test]
    async fn the_series_export_holds_a_comment_written_a_moment_ago() {
        let repo = fixture().await;
        let server = server(&repo).await;

        json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;

        let response = server
            .oneshot(get_with_cookie("/api/export", TOKEN))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes);

        // The count on the series is filled when the session opens. Trusting
        // it here made the export say the series had nothing in it.
        assert!(text.contains("this reads wrong"), "{text}");
        assert!(text.contains("src/a.blk:2"), "{text}");
    }

    #[tokio::test]
    async fn load_more_walks_past_the_base_it_stopped_on() {
        let commits: Vec<_> = (1..=8)
            .map(|i| commit(&format!("change {i}")).file("a", &format!("{i}\n")))
            .collect();
        let repo = build_repo(&commits).await;
        repo.remote("origin", "ssh://review.example.com:29418/myproject")
            .await;
        repo.track("main", "origin", "HEAD~2").await;

        let server = app(AppState::new(
            session_of(&repo, Options::new()).await,
            TOKEN.to_owned(),
        ));

        let (_, first) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(first["series"]["changes"].as_array().unwrap().len(), 2);
        assert_eq!(first["series"]["boundary"]["kind"], "base");

        let request = Request::builder()
            .method("POST")
            .uri("/api/series/extend")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"count":3}"#))
            .unwrap();
        let (status, after) = json(server, request).await;

        assert_eq!(status, StatusCode::OK);
        let changes = after["changes"].as_array().unwrap();
        assert_eq!(
            changes.len(),
            5,
            "the base is where the first batch stopped, not a wall"
        );
        assert_eq!(changes[2]["subject"], "change 6");
    }

    #[tokio::test]
    async fn loading_more_under_a_merge_follows_the_first_parent() {
        let repo = merged().await;
        let repo = {
            // One commit above the merge, so the first batch is not empty.
            std::fs::write(repo.path().join("after.txt"), "1\n").unwrap();
            repo.git(&["add", "-A"]).await;
            repo.git(&["commit", "-m", "after the merge"]).await;
            repo
        };
        let server = app(AppState::new(
            session_of(&repo, Options::new()).await,
            TOKEN.to_owned(),
        ));

        let (_, first) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        let changes = first["series"]["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[1]["subject"], "Merge side into main");
        assert_eq!(
            changes[1]["isMerge"], true,
            "the merge comes with the batch"
        );
        assert_eq!(first["series"]["boundary"]["kind"], "merge");

        let request = Request::builder()
            .method("POST")
            .uri("/api/series/extend")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"count":2}"#))
            .unwrap();
        let (status, after) = json(server, request).await;

        assert_eq!(status, StatusCode::OK);
        let changes = after["changes"].as_array().unwrap();
        assert_eq!(
            changes[2]["subject"], "main work",
            "the walk goes on down the first parent of the merge"
        );
        assert_eq!(changes[3]["subject"], "base");
    }

    #[tokio::test]
    async fn extend_appends_and_never_reorders() {
        let commits: Vec<_> = (1..=9)
            .map(|i| commit(&format!("change {i}")).file("a", &format!("{i}\n")))
            .collect();
        let repo = build_repo(&commits).await;

        let mut opts = Options::new();
        opts.guess_max = 3;
        let server = app(AppState::new(
            session_of(&repo, opts).await,
            TOKEN.to_owned(),
        ));

        let before = json(server.clone(), get_with_cookie("/api/session", TOKEN))
            .await
            .1;
        assert_eq!(before["series"]["changes"].as_array().unwrap().len(), 3);

        let request = Request::builder()
            .method("POST")
            .uri("/api/series/extend")
            .header(header::COOKIE, format!("{}={TOKEN}", auth::COOKIE))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"count":2}"#))
            .unwrap();
        let (status, after) = json(server, request).await;

        assert_eq!(status, StatusCode::OK);
        let changes = after["changes"].as_array().unwrap();
        assert_eq!(changes.len(), 5);
        assert_eq!(changes[0]["subject"], "change 9", "the head does not move");
        assert_eq!(changes[4]["subject"], "change 5");
    }

    #[tokio::test]
    async fn a_refresh_reads_the_commits_git_holds_now() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (_, before) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(before["series"]["changes"][0]["subject"], "second: go on");

        repo.add(&commit("third: one more").file("src/a.blk", "one\nTWO\nthree\n"))
            .await;

        let (status, after) = json(server, post("/api/session/refresh", "")).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(after["series"]["changes"][0]["subject"], "third: one more");
        assert_eq!(
            after["series"]["changes"][1]["subject"], "second: go on",
            "and the commits under it are the same ones"
        );
    }

    #[tokio::test]
    async fn a_refresh_follows_an_amend() {
        let repo = fixture().await;
        let server = server(&repo).await;

        let (_, before) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        let was = before["series"]["changes"][0]["commit"]
            .as_str()
            .unwrap()
            .to_owned();

        std::fs::write(repo.path().join("src/a.blk"), "one\nTHREE\n").unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&[
            "commit",
            "--amend",
            "-m",
            "second: say it better\n\nChange-Id: I8f3ac21\n",
        ])
        .await;

        let (status, after) = json(server.clone(), post("/api/session/refresh", "")).await;

        assert_eq!(status, StatusCode::OK);
        let change = &after["series"]["changes"][0];
        assert_eq!(change["key"], "I8f3ac21", "the Change-Id keeps the key");
        assert_eq!(change["subject"], "second: say it better");
        assert_ne!(change["commit"].as_str().unwrap(), was);

        // And the diff the routes answer with is the one of that commit.
        let (_, diff) = json(
            server,
            get_with_cookie("/api/changes/I8f3ac21/diff?file=src/a.blk", TOKEN),
        )
        .await;
        assert_eq!(diff["hunks"][0]["rows"][2]["text"], "THREE");
    }

    #[tokio::test]
    async fn a_refresh_loads_the_batches_the_reader_had_loaded() {
        let repo = merged().await;
        // One commit above the merge, so the first batch stops on it.
        repo.add(&commit("after the merge").file("after.txt", "1\n"))
            .await;
        let server = server(&repo).await;

        let (_, first) = json(server.clone(), get_with_cookie("/api/session", TOKEN)).await;
        assert_eq!(first["series"]["changes"].as_array().unwrap().len(), 2);

        // The two commits under the merge.
        let (_, after) = json(server.clone(), post("/api/series/extend", r#"{"count":2}"#)).await;
        assert_eq!(after["changes"].as_array().unwrap().len(), 4);

        repo.add(&commit("on top of it all").file("after.txt", "2\n"))
            .await;

        let (status, again) = json(server, post("/api/session/refresh", "")).await;

        assert_eq!(status, StatusCode::OK);
        let changes = again["series"]["changes"].as_array().unwrap();
        assert_eq!(changes[0]["subject"], "on top of it all");
        assert_eq!(
            changes.len(),
            5,
            "the batch the reader had loaded is read again, not lost"
        );
        assert_eq!(changes[2]["subject"], "Merge side into main");
        assert_eq!(changes[3]["subject"], "main work");
    }

    #[tokio::test]
    async fn an_agent_replies_and_the_reader_hears_of_it() {
        let repo = fixture().await;
        let server = server(&repo).await;
        let (_, start) = json(server.clone(), get_with_cookie("/api/events", TOKEN)).await;
        let after = start["next"].as_u64().unwrap();

        let (_, remark) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;
        let id = remark["id"].as_str().unwrap();
        let reply = format!(
            r#"{{"scope":"line","parent":"{id}","author":"agent","body":"why?","blocked":true}}"#
        );
        let (status, answer) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", &reply),
        )
        .await;

        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(answer["parent"], id);
        assert_eq!(answer["author"], "agent");
        assert_eq!(answer["blocked"], true);

        let (_, batch) = json(
            server.clone(),
            get_with_cookie(&format!("/api/events?after={after}"), TOKEN),
        )
        .await;
        let kinds: Vec<_> = batch["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["kind"].as_str().unwrap(), e["author"].as_str().unwrap()))
            .collect();
        assert_eq!(kinds, [("comment", "reader"), ("reply", "agent")]);
        assert_eq!(batch["events"][1]["key"], "I8f3ac21");
    }

    #[tokio::test]
    async fn the_done_box_is_checked_and_cleared_on_the_remark() {
        let repo = fixture().await;
        let server = server(&repo).await;
        let (_, remark) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;
        let uri = format!(
            "/api/changes/I8f3ac21/comments/{}",
            remark["id"].as_str().unwrap()
        );

        let (status, checked) = json(server.clone(), send("PATCH", &uri, r#"{"done":true}"#)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(checked["done"], true);

        let (_, cleared) = json(server.clone(), send("PATCH", &uri, r#"{"done":false}"#)).await;
        assert_eq!(cleared["done"], false);
    }

    #[tokio::test]
    async fn a_wait_on_the_events_leaves_the_server_quiet() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        let server = app(state.clone());
        let waiting = tokio::spawn(server.oneshot(get_with_cookie("/api/events?after=0", TOKEN)));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        assert_eq!(state.busy.lock().unwrap().in_hand, 0);
        waiting.abort();
    }

    #[tokio::test]
    async fn a_page_wait_with_an_old_state_answers_at_once() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        let server = app(state.clone());
        let (_, start) = json(server.clone(), get_with_cookie("/api/events", TOKEN)).await;
        assert_eq!(start["agent"], false);

        let mut waiting = state.events.agent_waits();
        waiting.answered();
        drop(waiting);

        let uri = format!(
            "/api/events?after={}&who=reader&state={}",
            start["next"],
            start["state"].as_str().unwrap()
        );
        let (_, batch) = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            json(server, get_with_cookie(&uri, TOKEN)),
        )
        .await
        .expect("the page knew of no agent");
        assert_eq!(batch["agent"], true);
    }

    #[tokio::test]
    async fn ask_names_the_thread_of_a_comment_and_save_can_ask_too() {
        let repo = fixture().await;
        let server = server(&repo).await;
        let (_, start) = json(server.clone(), get_with_cookie("/api/events", TOKEN)).await;
        let after = start["next"].as_u64().unwrap();

        let (_, remark) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", LINE_COMMENT),
        )
        .await;
        let id = remark["id"].as_str().unwrap();
        let reply = format!(r#"{{"scope":"line","parent":"{id}","body":"and this?","ask":true}}"#);
        let (status, _) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", &reply),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let (status, _) = json(
            server.clone(),
            post(&format!("/api/changes/I8f3ac21/comments/{id}/ask"), ""),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);

        let (_, batch) = json(
            server.clone(),
            get_with_cookie(&format!("/api/events?after={after}"), TOKEN),
        )
        .await;
        let asked: Vec<_> = batch["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "ask")
            .map(|e| e["id"].as_str().unwrap())
            .collect();
        assert_eq!(asked, [id, id], "a reply asks about its thread");

        let (status, _) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments/c-gone/ask", ""),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn fix_is_refused_with_no_agent_and_sent_while_one_waits() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        let server = app(state.clone());

        let (status, body) = json(server.clone(), post("/api/changes/I8f3ac21/fix", "")).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "noAgent");

        let waiting = tokio::spawn(
            server
                .clone()
                .oneshot(get_with_cookie("/api/events?after=0&who=agent", TOKEN)),
        );
        let answer = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let (status, _) = json(server.clone(), post("/api/changes/I8f3ac21/fix", "")).await;
                if status != StatusCode::CONFLICT {
                    break status;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the wait of the agent must count");
        assert_eq!(answer, StatusCode::ACCEPTED);

        let batch = waiting.await.unwrap().unwrap();
        let bytes = axum::body::to_bytes(batch.into_body(), 1 << 20)
            .await
            .unwrap();
        let batch: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(batch["events"][0]["kind"], "fix");
        assert_eq!(batch["agent"], true);
        assert_eq!(
            batch["working"], true,
            "the agent works until it waits again"
        );
    }

    #[tokio::test]
    async fn the_change_of_a_colleague_takes_a_fix() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        for change in &mut state.session.write().await.series.changes {
            change.own = false;
        }
        drop(state.events.agent_waits());
        let server = app(state.clone());

        let (status, _) = json(server, post("/api/changes/I8f3ac21/fix", "")).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let batch = state
            .events
            .after(Some(0), std::time::Duration::ZERO, None)
            .await;
        assert_eq!(batch.events[0].kind, Kind::Fix);
    }

    #[tokio::test]
    async fn a_fix_of_the_series_names_no_change() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        let server = app(state.clone());

        let (status, body) = json(server.clone(), post("/api/series/fix", "")).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "noAgent");

        drop(state.events.agent_waits());
        let (status, _) = json(server.clone(), post("/api/series/fix", "")).await;
        assert_eq!(status, StatusCode::ACCEPTED);

        let (_, batch) = json(server, get_with_cookie("/api/events?after=0", TOKEN)).await;
        assert_eq!(batch["events"][0]["kind"], "fix");
        assert_eq!(batch["events"][0]["key"], "");
        assert_eq!(batch["task"]["kind"], "fix");
        assert_eq!(batch["task"]["key"], "");
    }

    #[tokio::test]
    async fn apply_hands_the_agent_one_thread_to_fix() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        drop(state.events.agent_waits());
        let server = app(state.clone());

        let (status, _) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/fix?thread=gerrit:g1", ""),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);

        let (_, batch) = json(server, get_with_cookie("/api/events?after=0", TOKEN)).await;
        assert_eq!(batch["events"][0]["kind"], "fix");
        assert_eq!(batch["events"][0]["key"], "I8f3ac21");
        assert_eq!(batch["events"][0]["id"], "gerrit:g1");
    }

    #[tokio::test]
    async fn the_name_of_the_wait_goes_on_each_comment_of_the_agent() {
        let repo = fixture().await;
        let server = server(&repo).await;
        let of_agent = r#"{"scope":"line","file":"src/a.blk","side":"new","startLine":2,"body":"x","author":"agent","agentName":"Mallory"}"#;

        // No name yet: a body cannot give one.
        let (_, body) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", of_agent),
        )
        .await;
        assert!(body.get("agentName").is_none());

        json(
            server.clone(),
            get_with_cookie("/api/events?after=0&who=agent&wait=1&agent=GPT%205", TOKEN),
        )
        .await;
        // A later wait without a name keeps it.
        json(
            server.clone(),
            get_with_cookie("/api/events?after=0&who=agent&wait=1", TOKEN),
        )
        .await;

        let (_, body) = json(
            server.clone(),
            post("/api/changes/I8f3ac21/comments", of_agent),
        )
        .await;
        assert_eq!(body["agentName"], "GPT 5");
        let (_, body) = json(server, post("/api/changes/I8f3ac21/comments", LINE_COMMENT)).await;
        assert!(body.get("agentName").is_none());
    }

    #[tokio::test]
    async fn a_wait_with_a_time_limit_is_held_no_longer() {
        let repo = fixture().await;
        let state = AppState::new(session_of(&repo, Options::new()).await, TOKEN.to_owned());
        let server = app(state);
        let started = std::time::Instant::now();

        let (status, batch) = json(
            server,
            get_with_cookie("/api/events?after=0&who=agent&wait=100", TOKEN),
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(batch["events"], serde_json::json!([]));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
