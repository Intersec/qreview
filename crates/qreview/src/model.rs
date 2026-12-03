//! The types that cross the wire.
//!
//! These are the contract with the interface. A change here is a change to
//! `web/src/api/types.ts`, and a snapshot test says so.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    /// The top level directory of the repository.
    pub root: String,
    /// The canonical remote URL, when there is a remote.
    pub remote: Option<String>,
    /// The identity the comment store is keyed by.
    pub id: String,
    /// What the repository is called, for a person to read. The last part of
    /// the remote path, or the name of the directory.
    pub name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Series {
    pub repo: RepoInfo,
    /// The newest change of the series.
    pub head: String,
    /// The oldest change loaded so far.
    pub oldest: String,
    pub changes: Vec<ChangeSummary>,
    /// Why the walk stopped.
    pub boundary: Boundary,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSummary {
    /// The Change-Id, or `sha-<hash>` when the commit carries none.
    pub key: String,
    pub change_id: Option<String>,
    pub subject: String,
    pub author: String,
    pub commit: String,
    /// The parents of the commit, in order. Two or more mean a merge, and
    /// the base selector names each one.
    #[serde(default)]
    pub parents: Vec<String>,
    pub patch_set_count: usize,
    pub comment_count: usize,
    /// The reader marked this change read.
    pub reviewed: bool,
    pub is_merge: bool,
    /// The work that is not committed yet, not a commit of the history.
    #[serde(default)]
    pub worktree: bool,
    /// The lines the commit adds and removes against its first parent.
    /// Absent on a merge, and when git could not count them.
    #[serde(default)]
    pub lines: Option<LineCount>,
    /// The committer email of the commit equals `user.email`. False on the
    /// change of a colleague, section 5.9 of the design.
    #[serde(default = "own_by_default")]
    pub own: bool,
    /// The committer email of the commit, kept to decide `own`. A rebase
    /// makes the reader the committer and keeps the author.
    #[serde(skip)]
    pub email: String,
}

fn own_by_default() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LineCount {
    pub added: usize,
    pub removed: usize,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum BoundaryKind {
    /// Another line of history starts here. Never crossed in silence.
    Merge,
    /// A tag points at the commit. A release is a history boundary.
    Tag,
    /// The base that the rules resolved.
    Base,
    /// The guess stopped, and `reason` says on which signal.
    Guess,
    /// The batch filled up. Nothing is wrong; load more.
    Batch,
    /// The history has no parent left.
    Root,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Boundary {
    pub kind: BoundaryKind,
    /// The commit under the boundary. It is not loaded yet.
    pub commit: Option<String>,
    /// The subject of that commit, so the card says what comes next rather
    /// than a hash alone. Absent at the root, which has no commit.
    #[serde(default)]
    pub subject: Option<String>,
    /// How many commits still stand between the boundary and the base, when
    /// a base is known and the batch stopped short of it.
    #[serde(default)]
    pub remaining: Option<usize>,
    /// Shown on the card, for example "on origin/rel-3.0".
    pub reason: String,
    /// True when a guess produced this stop.
    pub guessed: bool,
    pub merge: Option<MergeInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MergeInfo {
    pub subject: String,
    pub parents: Vec<ParentInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ParentInfo {
    pub commit: String,
    /// What the commit is called, for example `side` or `origin/rel-3.0`.
    pub name: String,
    /// True when a remote-tracking ref reaches it. Following it would drag a
    /// whole branch into the review.
    pub remote: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

/// One file of a change, without its content.
///
/// The file list route answers with these. A change of 200 files must not
/// build 200 diffs to show the first one.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    /// Set on a rename or a copy.
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// The syntect language name.
    pub language: String,
    pub binary: bool,
    pub added: usize,
    pub removed: usize,
    /// The modes of git, such as `100644` and `100755`. Set only when the
    /// change alters the mode, as Gerrit shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_mode: Option<String>,
    /// What a browser can draw of the file itself. Set by the extension,
    /// as the blob route serves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
}

/// A file that a browser can draw, beside its diff or in its place.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Preview {
    /// A picture: PNG, JPEG, GIF, WebP, SVG and the other image types.
    Image,
    /// An HTML page, drawn with no script and no network.
    Page,
}

impl Preview {
    /// What the extension of a path says, and the type it is served as.
    pub fn of(path: &str) -> Option<(Self, String)> {
        let mime = mime_guess::from_path(path).first()?;
        let preview = match (mime.type_(), mime.subtype()) {
            (mime_guess::mime::IMAGE, _) => Self::Image,
            (mime_guess::mime::TEXT, mime_guess::mime::HTML) => Self::Page,
            _ => return None,
        };
        Some((preview, mime.essence_str().to_owned()))
    }
}

/// The comments of one change, in the order a review reads them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeComments {
    pub key: String,
    pub subject: String,
    pub commit: String,
    pub comments: Vec<crate::store::model::Comment>,
    /// The versions before this one that its remarks were written on,
    /// newest first. The pane heads each group of previous remarks with
    /// the one it belongs to.
    pub versions: Vec<Version>,
}

/// A version of a change that some of its remarks were written on.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub commit: String,
    /// The subject that version carried. Empty when git no longer has it,
    /// which is what a garbage collection leaves behind.
    pub subject: String,
}

/// One file of a change, with its content.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    #[serde(flatten)]
    pub file: FileEntry,
    pub hunks: Vec<Hunk>,
    /// How many lines the new side has, so the interface knows how much
    /// context sits between the hunks and after the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_count: Option<usize>,
    /// The server can render the file, so the page offers its rendered view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rendered: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    pub old_start: usize,
    pub old_lines: usize,
    pub new_start: usize,
    pub new_lines: usize,
    /// What git prints after the second `@@`, usually the enclosing function.
    pub header: String,
    pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RowKind {
    Context,
    Add,
    Remove,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub kind: RowKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
    /// The file has no newline after this line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_newline: bool,
    /// Syntax classes, from syntect. Empty until the file is highlighted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<Span>,
    /// Intra-line marks. Absent on a context row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<WordSpan>,
    /// Between two patch sets, the rebase brought this row rather than the
    /// work of the change. See `rebase.rs`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rebase: bool,
    /// Where the whitespace at the end of an added line starts. Gerrit marks
    /// it as an error, and so does `git diff`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing: Option<usize>,
}

/// A range of `Row::text` that carries a syntax class.
///
/// The offsets are UTF-16 code units, which is what a browser slices with.
/// They count bytes inside the server, until the row leaves it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start: usize,
    pub end: usize,
    /// A CSS class, for example `keyword control`.
    pub cls: String,
}

/// A range of `Row::text` that changed inside the line, in UTF-16 units.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WordSpan {
    pub start: usize,
    pub end: usize,
}

/// A remark already posted on Gerrit.
///
/// The id is the id of Gerrit when REST gives the remark. The ssh answer
/// carries no id, so this one is made from the patch set and the place, and
/// it is stable as long as the server answers the same thing.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostedComment {
    pub id: String,
    pub patch_set: usize,
    /// The name the server gave, or the next best thing it gave.
    pub author: String,
    pub body: String,
    pub file: String,
    /// Absent on a remark about the whole file.
    pub line: Option<usize>,
    /// The id of the remark that opens its thread. Its own id when it opens
    /// one, and always over ssh, which gives no reply link.
    pub thread: String,
    pub in_reply_to: Option<String>,
    /// Absent over ssh, which gives no state.
    pub unresolved: Option<bool>,
    /// When it was written, as Gerrit says it. Absent over ssh.
    pub updated: Option<String>,
    /// True when it was posted on an older patch set and carried to the
    /// version on the right, because its thread still waits. Gerrit shows
    /// such a thread with "From patchset N".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ported: bool,
}

/// A thread of Gerrit on a change, with what qreview knows of it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GerritThread {
    /// The id of the comment that opens it, which `gerrit:<id>` names.
    pub id: String,
    pub patch_set: usize,
    /// The revision of that patch set.
    pub commit: String,
    pub file: String,
    pub side: crate::store::model::Side,
    pub line: Option<usize>,
    /// Its newest comment on Gerrit waits for an answer.
    pub unresolved: bool,
    /// It waits for the reader: unresolved, and its newest comment is of
    /// somebody else. An unresolved question of the reader waits for the
    /// author instead.
    pub waits: bool,
    /// A reply written here resolves it, staged or sent.
    pub done: bool,
    /// The comments of Gerrit, oldest first.
    pub comments: Vec<PostedComment>,
    /// The replies written here, oldest first.
    pub replies: Vec<crate::store::model::Comment>,
}

/// Who wrote the lines of the file on the left of a diff.
///
/// Empty when the left has no history to read: a file the change adds, the
/// commit message, or the auto-merge of a merge, which is a tree.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Blame {
    /// Each commit once, in the order its first line comes.
    pub commits: Vec<BlameCommit>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlameCommit {
    pub commit: String,
    pub author: String,
    pub email: String,
    /// The author date, RFC 3339 in UTC.
    pub date: String,
    /// The whole message, from the subject to the last trailer.
    pub message: String,
    /// The path of the file in that commit. A later rename changes it.
    pub path: String,
    pub ranges: Vec<BlameRange>,
}

/// Lines of the file on the left that one commit wrote.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlameRange {
    pub start: usize,
    /// The last line of the range, included.
    pub end: usize,
    /// Where `start` stands in the commit that wrote it.
    pub origin: usize,
}
