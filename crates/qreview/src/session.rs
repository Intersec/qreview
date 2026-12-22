//! What one run of qreview knows.
//!
//! The command line builds it, the server shares it, and the interface reads
//! it through the API. Nothing here touches the working tree.

use anyhow::{Context, Result, bail};

use std::sync::Arc;

use crate::comments::{self, EditComment, NewComment, Target};
use crate::commitmsg;
use crate::diff;
use crate::gerrit::rest::{self, Rest};
use crate::gerrit::threads::{self, RestComment};
use crate::gerrit::{self, Coordinates};
use crate::git::blame as git_blame;
use crate::git::commit;
use crate::git::exec::Git;
use crate::git::merge::{self, Base};
use crate::highlight::{Highlighter, Markup};
use crate::lang::Languages;
use crate::model::{
    Blame, BlameCommit, BlameRange, ChangeSummary, FileDiff, FileEntry, FileStatus, RepoInfo,
    RowKind, Series,
};
use crate::patchset::{self, PatchSet};
use crate::rebase;
use crate::repo;
use crate::series::{self, Options, Plan};
use crate::store::Store;
use crate::store::model::{Author, ChangeFile, Comment};
use crate::worktree;

/// Above this many lines in one run, a context run comes back with no
/// syntax spans.
///
/// The spans are most of what a row weighs on the wire, and every one of
/// them is a DOM node in the browser. A reader who opens a whole file is
/// looking for a line in it, not reading it in colour.
const PLAIN_RUN: usize = 2000;

/// The most commits that one Gerrit query asks about. Each one costs the
/// server time: on one server, 5 commits took a second where 1 took 12 ms.
const PAGES_PER_QUERY: usize = 25;

pub struct Session {
    pub git: Git,
    pub repo: RepoInfo,
    pub langs: Languages,
    pub highlighter: Arc<Highlighter>,
    pub store: Store,
    pub plan: Plan,
    pub series: Series,
    /// The commits named with `--prev`, resolved.
    pub prevs: Vec<String>,
    /// Where the Gerrit server is, when the remote names one.
    pub gerrit: Option<Coordinates>,
    /// Show the tracked changes that are not committed as a change.
    pub worktree: bool,
    /// How the run asked for the series, kept so a refresh can ask again.
    opts: Options,
    /// The size of every batch the reader loaded past the first one. A
    /// refresh replays them, so a series read down to a merge comes back as
    /// deep as it was.
    extends: Vec<usize>,
    /// The earlier versions of a change that carries no `Change-Id`, found
    /// in the reflog. See `reflog.rs`.
    linked: std::collections::HashMap<String, Vec<String>>,
    /// One query per change, kept for the life of the run.
    gerrit_answers: tokio::sync::Mutex<std::collections::HashMap<String, Option<gerrit::Change>>>,
    /// The page of the change that holds each commit of a blame, or `None`
    /// when Gerrit holds none. Asked once per commit for the run.
    gerrit_pages: tokio::sync::Mutex<std::collections::HashMap<String, Option<String>>>,
    /// The file lists this run has read. Shared, so the task that reads the
    /// series ahead of the reader fills the same one.
    pub lists: Arc<diff::FileLists>,
    /// The REST API of Gerrit, and what it allows. Resolved on first use,
    /// and again after a refresh, which runs `gerrit.auth.command` again.
    rest: tokio::sync::Mutex<Option<RestState>>,
    /// The remarks of each change over REST, by the number of the change,
    /// or `None` when REST gave nothing. Asked once per change until a
    /// refresh.
    gerrit_threads: tokio::sync::Mutex<std::collections::HashMap<u64, Option<Vec<RestComment>>>>,
    /// The ids of the drafts of the reader on each change, or `None` when
    /// REST gave nothing. Asked once per change, until a refresh or a send.
    gerrit_drafts: tokio::sync::Mutex<std::collections::HashMap<u64, Option<Vec<String>>>>,
    /// Bumped by each send: a list read before it is not kept after it.
    drafts_generation: std::sync::atomic::AtomicU64,
    /// `git config user.email`, read once. `None` makes every change the
    /// reader's own.
    user_email: Option<String>,
    /// The remarks that the reader handed to the agent to send, by id. In
    /// memory: a restart hands nothing, and the remarks stay staged.
    handed: std::sync::Mutex<std::collections::HashMap<String, Handed>>,
    /// The comments of Gerrit that the agent read with its own credentials,
    /// by the number of the change. A refresh keeps them: only the agent
    /// can read them again.
    fed: tokio::sync::Mutex<std::collections::HashMap<u64, Fed>>,
}

/// A remark that the reader handed to the agent, and what the agent said
/// of it.
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Handed {
    pub id: String,
    pub key: String,
    /// Why Gerrit refused the draft, as the agent reports it. `None` while
    /// the agent works on it.
    pub error: Option<String>,
    /// The draft as the reader sent it: a later reply does not change what
    /// leaves.
    #[serde(skip)]
    pub draft: Draft,
}

/// The drafts of one change, built for the agent and not handed yet.
pub struct Handing {
    key: String,
    drafts: Vec<Draft>,
    failed: Vec<SendFailure>,
}

impl Handing {
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// What the agent read on Gerrit for one change.
#[derive(Clone, Debug, Default)]
struct Fed {
    comments: Vec<RestComment>,
    /// The ids of the drafts of the reader. `None` when the agent gave none.
    drafts: Option<Vec<String>>,
}

/// Which way a Send goes this run. See section 6.10 of the design.
#[derive(Clone, Copy, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SendPath {
    /// The REST API of Gerrit, with the authorization of the reader.
    Rest,
    /// The agent, with its own tools for Gerrit.
    Agent,
    /// Nothing sends.
    None,
}

impl RestStatus {
    /// Whether an agent may send in place of REST. Credentials that work
    /// always win, and a run without Gerrit sends nothing.
    pub fn agent_may_send(self) -> bool {
        matches!(
            self,
            RestStatus::Anonymous | RestStatus::Refused | RestStatus::Unreachable
        )
    }

    /// Which way a Send goes, when an agent listens or not.
    pub fn send_path(self, agent_listens: bool) -> SendPath {
        match self {
            RestStatus::Ok => SendPath::Rest,
            status if status.agent_may_send() && agent_listens => SendPath::Agent,
            _ => SendPath::None,
        }
    }
}

/// The drafts that the agent creates for one change: what `PUT
/// …/revisions/<revision>/drafts` would carry.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outbox {
    pub key: String,
    /// The number of the change on Gerrit.
    pub change: u64,
    pub project: String,
    pub url: String,
    pub drafts: Vec<Draft>,
}

/// One draft to create, for the remark `id`.
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub patch_set: usize,
    pub revision: String,
    /// The `CommentInput` of Gerrit. See section 6.7.
    pub input: serde_json::Value,
}

/// Why a report of the agent on a handed remark was not taken.
#[derive(Debug)]
pub enum Unsent {
    /// The reader did not hand the remark: the agent sends nothing on its
    /// own.
    NotHanded(String),
    /// The store could not be written. The remark stays handed.
    Store(anyhow::Error),
}

/// The drafts of a change, built, and the remarks that cannot be one.
struct Prepared {
    change: gerrit::Change,
    drafts: Vec<Draft>,
    failed: Vec<SendFailure>,
}

/// The address of the reader, or `None` when git has none.
async fn user_email(git: &Git) -> Option<String> {
    let email = git.text(&["config", "user.email"]).await.ok()?;
    let email = email.trim();
    (!email.is_empty()).then(|| email.to_owned())
}

/// What the REST API of Gerrit allows this run. See section 6.6 of the
/// design.
#[derive(Clone, Copy, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RestStatus {
    /// An authorization: the run reads and sends drafts.
    Ok,
    /// No `gerrit.auth.command`: the run reads what an anonymous reader may.
    Anonymous,
    /// The server refused the authorization, or the command gave none.
    Refused,
    /// Nothing answered, or no address is known.
    Unreachable,
    /// Gerrit is off, or the remote is no Gerrit.
    Off,
}

/// The client of the REST API, what it allows, and why not when it does
/// not.
#[derive(Clone, Debug)]
pub struct RestState {
    pub client: Option<Rest>,
    pub status: RestStatus,
    pub reason: Option<String>,
}

/// What a send did: the remarks that are drafts now, and the others.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub sent: Vec<String>,
    pub failed: Vec<SendFailure>,
    /// The remarks handed to the agent, which sends them.
    pub handed: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendFailure {
    pub id: String,
    pub error: String,
}

/// Above this size, a file is not served to be drawn. A rendered file shows
/// a figure, and a blob this large is something else that happens to be
/// named `.png`.
const MAX_DRAWN: u64 = 16 * 1024 * 1024;

/// What asking for a file of a version, to draw it, gives.
pub enum Drawable {
    Found {
        bytes: Vec<u8>,
        mime: String,
        preview: crate::model::Preview,
    },
    /// The version has no such file.
    Missing,
    /// The path names neither an image nor an HTML page, or is not a plain
    /// path of the tree.
    NotDrawable,
    TooLarge,
}

/// What asking for the rendered view of a file gives.
pub enum Rendering {
    Html(String),
    /// The version has no such file.
    Missing,
    /// The server renders no file of this language.
    NotRendered,
    TooLarge,
}

/// What a diff is read against.
#[derive(Clone, Debug, Default)]
pub enum Against {
    /// The parent of the commit, or the auto-merge when it is a merge.
    #[default]
    Parent,
    /// One of the bases a merge offers.
    Merge(Base),
    /// A tree named outright, which is how one patch set is read against
    /// another.
    Tree(String),
}

/// Which part of a blame to read.
///
/// The history under the series can take seconds to blame, and the series
/// alone takes milliseconds. So the interface asks for the lines of the
/// series first, and then for the whole file.
#[derive(Clone, Copy, Debug)]
pub enum BlamePart {
    /// The lines that a commit above the base of the series wrote. The
    /// others have no blame yet.
    Recent,
    /// Every line.
    Whole,
}

impl Session {
    /// Open a repository and load the first batch of its series.
    pub async fn open(cwd: &std::path::Path, opts: &Options, langs: Languages) -> Result<Self> {
        Self::with(cwd, opts, langs, Arc::new(Highlighter::new()), None).await
    }

    /// The same, with the parts the caller owns: a highlighter built once for
    /// the whole run, and a store rooted where the tests want it.
    pub async fn with(
        cwd: &std::path::Path,
        opts: &Options,
        langs: Languages,
        highlighter: Arc<Highlighter>,
        store: Option<Store>,
    ) -> Result<Self> {
        let git = Git::discover(cwd).await?;
        let repo = repo::info(&git).await?;
        // The coordinates come before the plan: rule 6 asks Gerrit which
        // branch the change is on, and only Gerrit knows.
        let coords = match opts.gerrit {
            true => gerrit::coords::of_remote(&git).await,
            false => None,
        };
        let (plan, batch) = series::first_batch(&git, opts, coords.as_ref()).await?;

        let oldest = batch
            .changes
            .last()
            .map(|c| c.commit.clone())
            .unwrap_or_else(|| plan.head.clone());

        let store = match store {
            Some(store) => store,
            None => Store::open(&repo.id)?,
        };

        let series = Series {
            repo: repo.clone(),
            head: plan.head.clone(),
            oldest,
            changes: batch.changes,
            boundary: batch.boundary,
        };

        let mut prevs = Vec::new();
        for rev in &opts.prevs {
            match commit::resolve(&git, rev).await {
                Ok(hash) => prevs.push(hash),
                Err(error) => eprintln!("qreview: --prev {rev} is not a commit: {error}"),
            }
        }

        let gerrit = match opts.gerrit {
            true => coords_of(&git, &plan.head, opts.integration_branch.as_deref()).await,
            false => None,
        };

        let mut session = Self {
            git,
            repo,
            langs,
            highlighter,
            store,
            plan,
            series,
            prevs,
            gerrit,
            worktree: opts.worktree,
            opts: opts.clone(),
            extends: Vec::new(),
            linked: std::collections::HashMap::new(),
            gerrit_answers: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            gerrit_pages: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            lists: Arc::new(diff::FileLists::default()),
            rest: tokio::sync::Mutex::new(None),
            gerrit_threads: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            gerrit_drafts: tokio::sync::Mutex::new(std::collections::HashMap::new()),
            drafts_generation: std::sync::atomic::AtomicU64::new(0),
            user_email: None,
            handed: std::sync::Mutex::new(std::collections::HashMap::new()),
            fed: tokio::sync::Mutex::new(std::collections::HashMap::new()),
        };
        session.user_email = user_email(&session.git).await;
        session.make_keys_unique();
        session.mark_own();
        session.link_versions().await;
        session.count_comments();
        session.count_patch_sets().await;
        session.count_lines().await;
        session.refresh_worktree().await;
        session.report_lost_prevs().await;

        Ok(session)
    }

    /// Find the earlier versions of the changes that carry no `Change-Id`.
    ///
    /// A `Change-Id` is what keeps a review under one key across an amend.
    /// Without one the key follows the sha, so the round before is filed
    /// under a name nothing claims. The reflog still has that commit, and
    /// `reflog.rs` says which of its commits belong to which change.
    ///
    /// Nothing is moved: the store keeps every file where it is. The linked
    /// versions become patch sets, and their remarks are read as remarks of
    /// the change they belong to, which is what they always were.
    ///
    /// A version an agent declared with `qreview migrate` comes first, with
    /// or without a `Change-Id`: it is a fact, where the reflog is a guess.
    pub(crate) async fn link_versions(&mut self) {
        self.linked =
            crate::reflog::earlier_versions(&self.git, &self.series.changes, &self.series.head)
                .await;

        for change in &self.series.changes {
            let declared = declared_versions(&self.store, &change.commit);
            if declared.is_empty() {
                continue;
            }
            let known = self.linked.entry(change.key.clone()).or_default();
            for commit in declared.into_iter().rev() {
                if !known.contains(&commit) {
                    known.insert(0, commit);
                }
            }
        }
    }

    /// Load the next batch, from the commit the boundary named.
    ///
    /// Loading more only appends. It never changes a diff already shown,
    /// because every change is diffed against its own parent.
    /// How many commits one batch loads, from the configuration.
    pub fn batch_size(&self) -> usize {
        self.opts.batch_size
    }

    pub async fn extend(&mut self, count: usize) -> Result<usize> {
        let Some(from) = self.series.boundary.commit.clone() else {
            return Ok(0);
        };

        // The base is where the first batch stopped. Going further back is
        // exactly what the reader asked for, so it no longer applies.
        let plan = Plan {
            base: None,
            ..self.plan.clone()
        };
        let batch = series::extend(&self.git, &plan, &from, count).await?;

        let changes = batch.changes;
        let added = changes.len();

        if let Some(last) = changes.last() {
            self.series.oldest = last.commit.clone();
        }
        self.series.changes.extend(changes);
        self.series.boundary = batch.boundary;
        self.plan = plan;
        self.extends.push(count);
        self.make_keys_unique();
        self.mark_own();
        self.link_versions().await;
        self.count_comments();
        self.count_patch_sets().await;
        self.count_lines().await;

        Ok(added)
    }

    /// Read the repository again, the way this run first read it.
    ///
    /// A commit amended, a commit added, a rebase, a branch checked out: the
    /// series on the screen is the one git held when the page loaded, and
    /// nothing in it says so. This is the reader asking what git holds now.
    ///
    /// The walk starts over from the head, and the batches the reader loaded
    /// are replayed, so a series read down past a merge comes back as deep
    /// as it was. A change the repository no longer holds leaves the series,
    /// and its remarks stay in the store: nothing but the reader deletes a
    /// remark, and a rebase away and back finds them again.
    pub async fn refresh(&mut self) -> Result<()> {
        let (plan, batch) =
            series::first_batch(&self.git, &self.opts, self.gerrit.as_ref()).await?;

        let oldest = batch
            .changes
            .last()
            .map(|c| c.commit.clone())
            .unwrap_or_else(|| plan.head.clone());

        self.series = Series {
            repo: self.repo.clone(),
            head: plan.head.clone(),
            oldest,
            changes: batch.changes,
            boundary: batch.boundary,
        };
        self.plan = plan;

        // The head can be another commit now, and the branch a change is
        // pushed to is read from the head.
        self.gerrit = match self.opts.gerrit {
            true => {
                coords_of(
                    &self.git,
                    &self.series.head,
                    self.opts.integration_branch.as_deref(),
                )
                .await
            }
            false => None,
        };
        // A patch set pushed since the page loaded is part of what git holds
        // now, so the answer kept for the run is thrown away.
        self.gerrit_answers.lock().await.clear();
        self.gerrit_pages.lock().await.clear();
        *self.rest.lock().await = None;
        self.gerrit_threads.lock().await.clear();
        self.gerrit_drafts.lock().await.clear();

        for count in std::mem::take(&mut self.extends) {
            // The boundary can be gone, and then there is nothing to walk.
            // That is an answer, not a failure.
            if let Err(error) = self.extend(count).await {
                eprintln!("qreview: the older commits could not be read again: {error}");
                break;
            }
        }

        self.make_keys_unique();
        self.mark_own();
        self.link_versions().await;
        self.count_comments();
        self.count_patch_sets().await;
        self.count_lines().await;
        self.refresh_worktree().await;

        Ok(())
    }

    /// Put the work that is not committed at the top of the series, take it
    /// away, or leave it alone.
    ///
    /// The interface asks for the session again at every reload, and the
    /// working tree has moved by then. This is where it catches up.
    pub async fn refresh_worktree(&mut self) {
        let had = self.series.changes.first().is_some_and(|c| c.worktree);
        let found = match self.worktree {
            true => self.uncommitted().await,
            false => None,
        };

        match (had, found) {
            (true, Some(change)) => self.series.changes[0] = change,
            (true, None) => {
                self.series.changes.remove(0);
                return;
            }
            (false, Some(change)) => self.series.changes.insert(0, change),
            (false, None) => return,
        }
        self.count_comments();
        self.count_lines().await;
    }

    /// The change the working tree stands for, when it stands for one.
    ///
    /// Only when the series is the checkout. A series read from another
    /// revision has nothing to do with what sits in the tree, and putting the
    /// tree on top of it would be a diff of two unrelated things.
    async fn uncommitted(&self) -> Option<ChangeSummary> {
        let head = commit::resolve(&self.git, "HEAD").await.ok()?;
        if head != self.series.head {
            return None;
        }
        let hash = worktree::commit_of(&self.git).await?;
        let info = commit::info(&self.git, &hash).await.ok()?;

        Some(worktree::summary(&hash, &info.author, &info.parents))
    }

    /// Say which commits named with `--prev` belong to no change.
    ///
    /// A `--prev` is placed by its `Change-Id`. A series rewritten commit by
    /// commit, rather than amended, carries new ones, and the version that
    /// was reviewed then belongs to nothing. It was dropped without a word,
    /// and the reader was left looking at a patch set list of one.
    async fn report_lost_prevs(&self) {
        let mut named = Vec::new();
        for hash in &self.prevs {
            if let Ok(info) = commit::info(&self.git, hash).await {
                named.push(info);
            }
        }

        for lost in patchset::unclaimed(&named, &self.series.changes) {
            let what = match lost.change_id() {
                Some(id) => format!("its Change-Id {id} names none of them"),
                None => "it carries no Change-Id, so nothing places it".to_owned(),
            };
            eprintln!(
                "qreview: --prev {} belongs to no change of the series: {what}.",
                &lost.hash[..lost.hash.len().min(12)]
            );
        }
    }

    /// The versions before this one that these remarks were written on.
    ///
    /// Newest first, each with the subject it carried, so the pane can head
    /// a group of previous remarks with the version it belongs to. A commit
    /// git no longer has keeps its sha and loses its subject.
    async fn versions_of(&self, comments: &[Comment], current: &str) -> Vec<crate::model::Version> {
        let mut seen: Vec<&str> = Vec::new();
        for comment in comments {
            let named = comment.commit.as_str();
            if !named.is_empty() && named != current && !seen.contains(&named) {
                seen.push(named);
            }
        }

        let mut found = Vec::with_capacity(seen.len());
        for commit in seen {
            let info = commit::info(&self.git, commit).await.ok();
            found.push((
                info.as_ref().map(|i| i.date.clone()).unwrap_or_default(),
                crate::model::Version {
                    commit: commit.to_owned(),
                    subject: info.map(|i| i.subject).unwrap_or_default(),
                },
            ));
        }
        // Newest first: the round just before this one is the one a reader
        // is answering, and the older ones sink under it.
        found.sort_by(|a, b| b.0.cmp(&a.0));

        found.into_iter().map(|(_, version)| version).collect()
    }

    /// The versions of a change that carry a remark, and are not the one
    /// under review.
    ///
    /// An amend gives the change a new sha. The remarks stay, keyed by the
    /// `Change-Id`, and each names the commit it was written against. That
    /// name is the version the reader reviewed last time, found without
    /// being told. A commit git no longer has is dropped later, by
    /// `patchset::of_change`.
    pub fn reviewed_versions(&self, key: &str, current: &str) -> Vec<String> {
        let Ok(file) = self.store.load(key, "") else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();

        for comment in &file.comments {
            if comment.commit.is_empty() || comment.commit == current {
                continue;
            }
            if !out.contains(&comment.commit) {
                out.push(comment.commit.clone());
            }
        }

        // And the ones the reflog links to a change with no `Change-Id`.
        for commit in self.linked.get(key).into_iter().flatten() {
            if commit != current && !out.contains(commit) {
                out.push(commit.clone());
            }
        }
        out
    }

    /// The remarks already posted on Gerrit for a change.
    ///
    /// Read only: qreview writes nothing to the server. Gerrit is optional,
    /// so a change the server does not know, a query that failed, or a
    /// server with no such option all answer with nothing at all.
    pub async fn posted_comments(&self, key: &str) -> Vec<gerrit::posted::Posted> {
        let Some(rev) = self.commit_of(key) else {
            return Vec::new();
        };
        let Ok(info) = commit::info(&self.git, &rev).await else {
            return Vec::new();
        };
        let Some(change) = self.ask_gerrit(&info).await else {
            return Vec::new();
        };

        match self.gerrit_threads(&change).await {
            Some(found) => gerrit::posted::of_rest(&self.git, &change, &found).await,
            None => gerrit::posted::of_change(&self.git, &change).await,
        }
    }

    /// True when the revision is the work that is not committed.
    pub fn is_worktree(&self, rev: &str) -> bool {
        self.series
            .changes
            .iter()
            .any(|change| change.worktree && change.commit == rev)
    }

    /// The tree a change is diffed against.
    ///
    /// A normal change is diffed against its first parent, or against the
    /// empty tree when it is a root commit. A merge takes the base the reader
    /// picked, and the auto-merge by default.
    pub async fn base_of(&self, rev: &str, against: &Against) -> Result<String> {
        if let Against::Tree(tree) = against {
            return Ok(tree.clone());
        }

        let info = commit::info(&self.git, rev).await?;

        if let Against::Merge(base) = against
            && let Some(tree) = merge::base_of(&self.git, &info, *base).await
        {
            return Ok(tree);
        }

        // A merge with no base asked for reads against the auto-merge, the
        // way Gerrit shows one.
        if info.is_merge()
            && matches!(against, Against::Parent)
            && let Some(tree) = merge::auto_merge_tree(&self.git, &info).await
        {
            return Ok(tree);
        }

        Ok(info
            .parents
            .first()
            .cloned()
            .unwrap_or_else(|| diff::EMPTY_TREE.to_owned()))
    }

    /// The files a change touches.
    /// The files a review shows, the commit message first.
    ///
    /// `qreview list` prints the work a change does, and the message is not
    /// part of that. The interface reviews it like a file, so only the
    /// interface asks for this list.
    pub async fn review_files(
        &self,
        rev: &str,
        against: &Against,
        how: &diff::How,
    ) -> Result<Vec<FileEntry>> {
        let mut entries = self.files(rev, against, how).await?;

        // The work that is not committed carries no message to review. The
        // one on the synthetic commit is a label this tool wrote.
        if !self.is_worktree(rev)
            && let Some(new) = commitmsg::text(&self.git, rev).await
        {
            let old = self.message_base(against).await;
            entries.insert(0, commitmsg::entry(&old, &new));
        }
        Ok(entries)
    }

    /// Every comment of the session, change by change, in the order a review
    /// reads them: the oldest commit first, and inside it the order of the
    /// export.
    pub async fn all_comments(&self) -> Vec<crate::model::ChangeComments> {
        let mut out = Vec::new();

        for change in self.series.changes.iter().rev() {
            let Ok(file) = self.comments(&change.key, &change.subject) else {
                continue;
            };
            if file.comments.is_empty() {
                continue;
            }
            let mut comments = file.comments;
            comments::in_reading_order(&mut comments);
            let versions = self.versions_of(&comments, &change.commit).await;

            out.push(crate::model::ChangeComments {
                key: change.key.clone(),
                subject: change.subject.clone(),
                commit: change.commit.clone(),
                comments,
                versions,
            });
        }
        out
    }

    /// The message the reviewed one is read against.
    ///
    /// Only another patch set carries one. The parent of a change carries
    /// another message, and a diff of the two says nothing about the work.
    async fn message_base(&self, against: &Against) -> String {
        match against {
            Against::Tree(other) => commitmsg::text(&self.git, other).await.unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// The file list of a pair of trees, from what is kept or from git.
    ///
    /// Every read of a file asks for it, only to learn the old path of a
    /// rename. Asking git again would run the rename and copy detection
    /// again, which on a large repository is most of what a read costs.
    async fn entries(&self, base: &str, rev: &str, how: &diff::How) -> Result<Vec<FileEntry>> {
        self.lists.of(&self.git, base, rev, how).await
    }

    pub async fn files(
        &self,
        rev: &str,
        against: &Against,
        how: &diff::How,
    ) -> Result<Vec<FileEntry>> {
        let base = self.base_of(rev, against).await?;
        let mut entries = self.entries(&base, rev, how).await?;

        // Two versions of one change, read against each other. Between them
        // sits everything the rebase brought, and none of it is the work.
        // Only the files the change itself touches are worth a row.
        if let Against::Tree(other) = against
            && let Some(touched) = self.touched_by(&[rev, other], how).await
        {
            entries.retain(|entry| {
                touched.contains(&entry.path)
                    || entry
                        .old_path
                        .as_ref()
                        .is_some_and(|old| touched.contains(old))
            });
        }

        if let Some(sides) = self.rebase_sides(rev, against).await {
            self.leave_rebase_out(&sides, &mut entries, how).await;
        }

        for entry in &mut entries {
            entry.language = self.langs.of(&entry.path).unwrap_or_default().to_owned();
        }
        Ok(entries)
    }

    /// The two patch sets and their parents, when a rebase sits between the
    /// two versions read one against the other.
    async fn rebase_sides(&self, rev: &str, against: &Against) -> Option<rebase::Sides> {
        let Against::Tree(other) = against else {
            return None;
        };
        let new = commit::info(&self.git, rev).await.ok()?;
        let old = commit::info(&self.git, other).await.ok()?;
        let new_parent = new.parents.first()?.clone();
        let old_parent = old.parents.first()?.clone();

        // A version written on top of the other is no rebase, and Gerrit
        // leaves that pair alone too.
        if old_parent == new_parent || new_parent == old.hash || old_parent == new.hash {
            return None;
        }
        Some(rebase::Sides {
            old: old.hash,
            new: new.hash,
            old_parent,
            new_parent,
        })
    }

    /// Where a file of the diff between two patch sets stands in the four
    /// trees.
    async fn rebase_paths(
        &self,
        sides: &rebase::Sides,
        entry: &FileEntry,
        how: &diff::How,
    ) -> rebase::Paths {
        let new = (entry.status != FileStatus::Deleted).then(|| entry.path.clone());
        let old = (entry.status != FileStatus::Added)
            .then(|| entry.old_path.clone().unwrap_or_else(|| entry.path.clone()));
        let (own_old, own_new) = tokio::join!(
            self.entries(&sides.old_parent, &sides.old, how),
            self.entries(&sides.new_parent, &sides.new, how),
        );
        let (own_old, own_new) = (own_old.unwrap_or_default(), own_new.unwrap_or_default());

        rebase::Paths {
            old_parent: rebase::parent_path(&own_old, old.as_deref(), new.as_deref()),
            new_parent: rebase::parent_path(&own_new, new.as_deref(), old.as_deref()),
            old,
            new,
        }
    }

    /// Take what the rebase brought out of the file list: out of the counts,
    /// and out of the list for a file that holds nothing else.
    ///
    /// The marks are best effort. If git fails to read them, the list stays
    /// as git gave it.
    async fn leave_rebase_out(
        &self,
        sides: &rebase::Sides,
        entries: &mut Vec<FileEntry>,
        how: &diff::How,
    ) {
        let mut paths = Vec::with_capacity(entries.len());
        for entry in entries.iter() {
            paths.push(self.rebase_paths(sides, entry, how).await);
        }
        let Ok(reads) = rebase::Reads::of(&self.git, sides, &paths, how.ignore_ws, true).await
        else {
            return;
        };

        let mut kept = Vec::with_capacity(entries.len());
        for (mut entry, paths) in entries.drain(..).zip(&paths) {
            let brought = reads.brought(paths);
            // Gerrit keeps a rename or a copy: the new name is news.
            let named = matches!(entry.status, FileStatus::Renamed | FileStatus::Copied);
            if brought.all && !named {
                continue;
            }
            entry.added = entry.added.saturating_sub(brought.added);
            entry.removed = entry.removed.saturating_sub(brought.removed);
            kept.push(entry);
        }
        *entries = kept;
    }

    /// The files that these commits touch, each against its own parent.
    async fn touched_by(
        &self,
        revs: &[&str],
        how: &diff::How,
    ) -> Option<std::collections::HashSet<String>> {
        let mut touched = std::collections::HashSet::new();

        for rev in revs {
            let info = commit::info(&self.git, rev).await.ok()?;
            let parent = info
                .parents
                .first()
                .cloned()
                .unwrap_or_else(|| diff::EMPTY_TREE.to_owned());

            for entry in self.entries(&parent, rev, how).await.ok()? {
                if let Some(old) = entry.old_path {
                    touched.insert(old);
                }
                touched.insert(entry.path);
            }
        }
        Some(touched)
    }

    /// The diff of one file of a change.
    pub async fn diff(
        &self,
        rev: &str,
        path: &str,
        against: &Against,
        how: &diff::How,
    ) -> Result<Option<FileDiff>> {
        if commitmsg::is(path) {
            return Ok(self.message_diff(rev, against, how).await);
        }

        let base = self.base_of(rev, against).await?;
        let old = self
            .entries(&base, rev, how)
            .await?
            .into_iter()
            .find(|e| e.path == path)
            .and_then(|e| e.old_path);

        let mut found = diff::file(&self.git, &base, rev, path, old.as_deref(), how).await?;

        if let Some(file) = found.as_mut()
            && let Some(sides) = self.rebase_sides(rev, against).await
        {
            let paths = self.rebase_paths(&sides, &file.file, how).await;
            let files = std::slice::from_ref(&paths);
            // Best effort, like the list: unmarked rows are the diff of git.
            if let Ok(reads) =
                rebase::Reads::of(&self.git, &sides, files, how.ignore_ws, false).await
            {
                rebase::mark(file, &reads.rebase(&paths));
            }
        }

        if let Some(file) = found.as_mut() {
            let language = self.langs.of(path).map(str::to_owned);
            file.file.language = language.clone().unwrap_or_default();
            file.rendered = !file.file.binary
                && file.file.status != crate::model::FileStatus::Deleted
                && self.highlighter.markup(language.as_deref(), path).is_some();

            if !file.file.binary && how.syntax {
                self.paint(file, rev, &base, old.as_deref(), language.as_deref())
                    .await;
            }

            // The last step before a row leaves the server: the browser
            // slices by UTF-16 units, and everything above counts bytes.
            for hunk in &mut file.hunks {
                for row in &mut hunk.rows {
                    crate::offsets::to_utf16(row);
                }
            }
        }
        Ok(found)
    }

    /// The diff of the commit message.
    async fn message_diff(
        &self,
        rev: &str,
        against: &Against,
        how: &diff::How,
    ) -> Option<FileDiff> {
        let new = commitmsg::text(&self.git, rev).await?;
        let old = self.message_base(against).await;
        let mut file = commitmsg::diff(&old, &new, how.context);

        for hunk in &mut file.hunks {
            for row in &mut hunk.rows {
                crate::offsets::to_utf16(row);
            }
        }
        Some(file)
    }

    /// A run of lines of a file, as context rows.
    ///
    /// The diff carries only what changed and the few lines around it. This
    /// is how the reader opens the rest, a piece at a time. A long run comes
    /// back without its colors; see `PLAIN_RUN`.
    pub async fn lines(
        &self,
        rev: &str,
        path: &str,
        from: usize,
        to: usize,
    ) -> Result<Vec<crate::model::Row>> {
        let message = commitmsg::is(path);
        let read = match message {
            true => commitmsg::text(&self.git, rev)
                .await
                .map(|text| (String::new(), text)),
            false => self.blob_text(rev, path).await,
        };
        let Some((blob, text)) = read else {
            return Ok(Vec::new());
        };

        let from = from.max(1);
        let to = to.min(text.lines().count());
        if to < from {
            return Ok(Vec::new());
        }

        // The run that is really read, not the one that was asked for: a
        // run that reaches past the end of the file is a short one.
        let long = to - from + 1 > PLAIN_RUN;
        let (text, spans) = match message || long {
            true => (text, crate::highlight::Lines::default()),
            false => {
                let language = self.langs.of(path).map(str::to_owned);
                match self
                    .paint_text(blob, text, language, path.to_owned(), to)
                    .await
                {
                    Some(painted) => painted,
                    None => return Ok(Vec::new()),
                }
            }
        };

        let all: Vec<&str> = text.lines().collect();
        let mut rows = Vec::new();

        for number in from..=to {
            let mut row = crate::model::Row {
                kind: RowKind::Context,
                old_line: None,
                new_line: Some(number),
                text: all[number - 1].to_owned(),
                no_newline: false,
                tokens: spans.get(number - 1).cloned().unwrap_or_default(),
                words: Vec::new(),
                rebase: false,
                trailing: None,
            };
            crate::offsets::to_utf16(&mut row);
            rows.push(row);
        }
        Ok(rows)
    }

    /// A Markdown or AsciiDoc file of a version, rendered, with the marks of
    /// its diff against `against`. See design section 3.8.
    pub async fn rendered(
        &self,
        rev: &str,
        path: &str,
        against: &Against,
        how: &diff::How,
    ) -> Result<Rendering> {
        let language = self.langs.of(path).map(str::to_owned);
        let Some(markup) = self.highlighter.markup(language.as_deref(), path) else {
            return Ok(Rendering::NotRendered);
        };
        let Some((_, text)) = self.blob_text(rev, path).await else {
            return Ok(Rendering::Missing);
        };
        if text.len() > crate::markdown::MAX_BYTES {
            return Ok(Rendering::TooLarge);
        }
        // Only where the lines changed matters, so the diff is not colored.
        let plain = diff::How {
            syntax: false,
            ..*how
        };
        let changes = self
            .diff(rev, path, against, &plain)
            .await?
            .map(|file| crate::markdown::Changes::of(&file.hunks))
            .unwrap_or_default();

        let highlighter = self.highlighter.clone();
        let langs = self.langs.clone();
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let html = tokio::task::spawn_blocking(move || {
            // A fence or a source block names a language the way an
            // extension does, so the map of the repository applies to it too.
            let paint = |fence: &str, code: &str| {
                let name = langs.of(&format!("fence.{fence}")).unwrap_or(fence);
                highlighter.spans(code, name)
            };
            match markup {
                Markup::Markdown => crate::markdown::render(&text, &dir, &changes, &paint),
                Markup::AsciiDoc => crate::asciidoc::render(&text, &dir, &changes, &paint),
            }
        })
        .await?;

        Ok(Rendering::Html(html))
    }

    /// A file of the tree of a version that a browser draws: an image of
    /// the change, a figure of a rendered file, or an HTML page.
    ///
    /// Read from the object database, like every other blob. The path must
    /// be a plain path of the tree: no `.` or `..` part, no leading slash.
    pub async fn drawable(&self, rev: &str, path: &str) -> Result<Drawable> {
        let plain = !path.is_empty()
            && path
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != "..");
        let (true, Some((preview, mime))) = (plain, crate::model::Preview::of(path)) else {
            return Ok(Drawable::NotDrawable);
        };

        let spec = format!("{rev}:{path}");
        let Ok(size) = self.git.text(&["cat-file", "-s", &spec]).await else {
            return Ok(Drawable::Missing);
        };
        if size.trim().parse::<u64>().unwrap_or(u64::MAX) > MAX_DRAWN {
            return Ok(Drawable::TooLarge);
        }
        let bytes = self.git.bytes(&["cat-file", "blob", &spec]).await?;

        Ok(Drawable::Found {
            bytes,
            mime,
            preview,
        })
    }

    /// Put the syntax spans on every row.
    ///
    /// A line is highlighted with the whole file around it, never alone: a
    /// block comment or a multi-line string needs the lines before it.
    async fn paint(
        &self,
        file: &mut FileDiff,
        rev: &str,
        base: &str,
        old_path: Option<&str>,
        language: Option<&str>,
    ) {
        let path = file.file.path.clone();
        let (last_old, last_new) = last_lines(file);

        // Both sides at once. Each one runs its git reads and then its own
        // highlight thread, so a file costs one pass of waiting, not two.
        // Neither goes past the last line the hunks reach: the rest of a
        // large file costs seconds and no row shows it.
        let (new_side, old_side) = tokio::join!(
            self.blob(rev, &path, language, &path, last_new),
            self.blob(base, old_path.unwrap_or(&path), language, &path, last_old),
        );

        file.line_count = new_side.as_ref().map(|(count, _)| *count);
        let new_side = new_side.map(|(_, lines)| lines);
        let old_side = old_side.map(|(_, lines)| lines);

        for hunk in &mut file.hunks {
            for row in &mut hunk.rows {
                let (side, line) = match row.kind {
                    RowKind::Remove => (&old_side, row.old_line),
                    _ => (&new_side, row.new_line),
                };
                let Some(spans) = side
                    .as_ref()
                    .and_then(|lines| lines.get(line?.checked_sub(1)?))
                else {
                    continue;
                };
                row.tokens = spans.clone();
            }
        }
    }

    /// Read one side of a file and highlight it down to line `upto`.
    async fn blob(
        &self,
        rev: &str,
        path: &str,
        language: Option<&str>,
        for_path: &str,
        upto: usize,
    ) -> Option<(usize, crate::highlight::Lines)> {
        let (text, lines) = self.read_blob(rev, path, language, for_path, upto).await?;

        Some((text.lines().count(), lines))
    }

    /// The text of a blob and its syntax spans.
    ///
    /// The highlight is plain computation, and on a file of a few hundred
    /// kilobytes it runs for a second. A runtime thread must stay free to
    /// answer the other requests, so that second is spent on the blocking
    /// pool.
    async fn read_blob(
        &self,
        rev: &str,
        path: &str,
        language: Option<&str>,
        for_path: &str,
        upto: usize,
    ) -> Option<(String, crate::highlight::Lines)> {
        let (blob, text) = self.blob_text(rev, path).await?;

        self.paint_text(
            blob,
            text,
            language.map(str::to_owned),
            for_path.to_owned(),
            upto,
        )
        .await
    }

    /// The hash and the text of a blob, with no highlight pass.
    ///
    /// Split from the pass because a run that is shown without colors reads
    /// the text and nothing else.
    async fn blob_text(&self, rev: &str, path: &str) -> Option<(String, String)> {
        let spec = format!("{rev}:{path}");
        let blob = self.git.text(&["rev-parse", &spec]).await.ok()?;
        let blob = blob.trim().to_owned();
        let text = self.git.text(&["cat-file", "blob", &blob]).await.ok()?;

        Some((blob, text))
    }

    /// Paint a text that is already read, down to line `upto`.
    async fn paint_text(
        &self,
        blob: String,
        text: String,
        language: Option<String>,
        for_path: String,
        upto: usize,
    ) -> Option<(String, crate::highlight::Lines)> {
        let highlighter = self.highlighter.clone();

        tokio::task::spawn_blocking(move || {
            let lines = highlighter.lines_upto(&blob, &text, language.as_deref(), &for_path, upto);
            (text, lines)
        })
        .await
        .ok()
    }

    /// The commit a change key names, inside the loaded series.
    ///
    /// A key that is not there is not a failure. It is a question with the
    /// answer "no", and the route turns it into a 404.
    pub fn commit_of(&self, key: &str) -> Option<String> {
        self.series
            .changes
            .iter()
            .find(|c| c.key == key)
            .map(|change| change.commit.clone())
    }

    /// Make sure no two changes answer to the same key.
    ///
    /// A series can carry the same `Change-Id` twice: a cherry-pick that
    /// kept the trailer, a revert, a rebase that went wrong. Both changes
    /// then answered to one key, so both opened the same files and shared
    /// one review. The later one falls back to its hash, which is what a
    /// commit with no trailer at all uses.
    fn make_keys_unique(&mut self) {
        let mut seen = std::collections::HashSet::new();

        for change in &mut self.series.changes {
            if !seen.insert(change.key.clone()) {
                change.key = format!("sha-{}", change.commit);
                seen.insert(change.key.clone());
            }
        }
    }

    /// Tell the changes of a colleague from the reader's own, section 5.9 of
    /// the design. The work that is not committed is always the reader's.
    fn mark_own(&mut self) {
        let Some(mine) = &self.user_email else {
            return;
        };
        for change in &mut self.series.changes {
            change.own = change.worktree || change.email.is_empty() || &change.email == mine;
        }
    }

    /// Put the comment counts on the series.
    ///
    /// A change file that cannot be read counts as zero here. The series must
    /// still load, and the failure is said where the change opens.
    fn count_comments(&mut self) {
        for change in &mut self.series.changes {
            let counts = comments::counts(&self.store, &change.key, &change.commit);
            change.comment_count = counts.total;
            change.reviewed = counts.reviewed;
        }
    }

    /// Put the line counts on the changes that have none yet.
    ///
    /// A failure leaves them absent. The series must still load, and the
    /// pane shows no count rather than a wrong one.
    async fn count_lines(&mut self) {
        let wanted: Vec<&str> = self
            .series
            .changes
            .iter()
            .filter(|c| c.lines.is_none() && !c.is_merge)
            .map(|c| c.commit.as_str())
            .collect();

        let counts = match diff::line_counts(&self.git, &wanted).await {
            Ok(counts) => counts,
            Err(error) => {
                crate::trace::note(|| format!("the lines of the series were not counted: {error}"));
                return;
            }
        };
        for change in &mut self.series.changes {
            if let Some(count) = counts.get(&change.commit) {
                change.lines.get_or_insert(*count);
            }
        }
    }

    /// The patch sets of a change, oldest first.
    ///
    /// Gerrit is asked once per change and the answer is kept. A failure
    /// there leaves the local list working, because the local list is the
    /// part the reader owns.
    pub async fn patch_sets(&self, key: &str) -> Result<Vec<PatchSet>> {
        let rev = self
            .commit_of(key)
            .with_context(|| format!("no change {key} in the series"))?;
        let info = commit::info(&self.git, &rev).await?;

        // The work that is not committed has one version: the one on the
        // disk. It has no Change-Id either, so a `--prev` with none would
        // otherwise be read as an older version of it.
        if self.is_worktree(&rev) {
            return patchset::of_change(&self.git, &info, &[]).await;
        }

        // The versions the reader named, and the ones the store remembers
        // from the remarks written on them. The second is what makes a
        // second round work without `--prev`.
        let mut older = self.prevs.clone();
        older.extend(self.reviewed_versions(key, &rev));

        let mut sets = patchset::of_change(&self.git, &info, &older).await?;

        if let Some(change) = self.ask_gerrit(&info).await {
            sets = patchset::merge_gerrit(sets, &change.patch_sets);
            if let Some(found) = self.gerrit_threads(&change).await {
                patchset::count_threads(&mut sets, &found);
            }
        }

        for set in &mut sets {
            set.available = self.has_commit(&set.commit).await;
        }
        Ok(sets)
    }

    /// What Gerrit knows about a change, asked once.
    async fn ask_gerrit(&self, info: &commit::CommitInfo) -> Option<gerrit::Change> {
        let change_id = info.change_id()?;

        let mut answers = self.gerrit_answers.lock().await;
        if let Some(known) = answers.get(change_id) {
            return known.clone();
        }
        let coords = self.gerrit.as_ref()?;

        let answer = match gerrit::query(coords, change_id, &info.hash).await {
            Ok(answer) => answer,
            Err(error) => {
                // Say it once, and go on. The local review is what matters.
                eprintln!("qreview: {error}");
                None
            }
        };
        answers.insert(change_id.to_owned(), answer.clone());

        answer
    }

    /// The name of the branch being reviewed, for a person to read.
    ///
    /// Gerrit knows it and nothing else does: `.gerrit-branch` names the
    /// integration branch, and work pushed to a feature branch under it
    /// carries that same file. So the answer for the newest change wins, and
    /// the rest is a fallback for a series the server never heard of.
    pub async fn branch(&self) -> String {
        if let Some(change) = self.series.changes.first()
            && let Some(answer) = self.gerrit_change(&change.key).await
        {
            return answer.branch;
        }

        if let Some(coords) = &self.gerrit
            && let Some(branch) = &coords.branch
        {
            return branch.clone();
        }

        let out = self
            .git
            .text(&["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap_or_default();
        let name = out.trim();

        match name {
            "" | "HEAD" => "detached".to_owned(),
            other => other.to_owned(),
        }
    }

    /// What the repository is called, for a person to read.
    pub fn project(&self) -> String {
        self.repo.name.clone()
    }

    /// The REST API of Gerrit, and what it allows. Resolved once.
    pub async fn gerrit_rest(&self) -> RestState {
        let mut kept = self.rest.lock().await;
        if let Some(state) = kept.as_ref() {
            return state.clone();
        }
        let state = self.resolve_rest().await;
        *kept = Some(state.clone());
        state
    }

    async fn resolve_rest(&self) -> RestState {
        let Some(coords) = self.gerrit.as_ref() else {
            return RestState {
                client: None,
                status: RestStatus::Off,
                reason: Some("Gerrit is off for this run, or origin is no Gerrit".to_owned()),
            };
        };

        // The page of a change that the ssh query already gave says where
        // the server is, and costs no second query.
        let known = self
            .gerrit_answers
            .lock()
            .await
            .values()
            .flatten()
            .find_map(|change| rest::base_of(&change.url));
        let base = match (&self.opts.gerrit_url, known) {
            (Some(url), _) => rest::configured(url),
            (None, Some(base)) => Ok(base),
            (None, None) => gerrit::rest_address(None, coords).await,
        };
        let base = match base {
            Ok(base) => base,
            Err(error) => {
                return RestState {
                    client: None,
                    status: RestStatus::Unreachable,
                    reason: Some(format!("{error:#}")),
                };
            }
        };

        match &self.opts.gerrit_auth {
            Some(command) => RestState {
                client: Some(Rest::new(
                    &base,
                    Some(rest::Auth::new(
                        command.clone(),
                        std::io::IsTerminal::is_terminal(&std::io::stdin()),
                    )),
                )),
                status: RestStatus::Ok,
                reason: None,
            },
            None => RestState {
                client: Some(Rest::new(&base, None)),
                status: RestStatus::Anonymous,
                reason: Some(format!(
                    "No gerrit.auth.command in the configuration of the user: \
                     qreview reads {base} as an anonymous reader, and sends no draft"
                )),
            },
        }
    }

    /// Gerrit refused the authorization, or did not answer. Nothing more is
    /// asked this run, until a refresh.
    async fn rest_failed(&self, error: &rest::Failed) {
        let (status, error) = match error {
            rest::Failed::Refused(error) => (RestStatus::Refused, error),
            rest::Failed::Unreachable(error) => (RestStatus::Unreachable, error),
            rest::Failed::Answer(_) => return,
        };
        if let Some(state) = self.rest.lock().await.as_mut() {
            // An anonymous reader that the server turns away holds no
            // authorization to refuse: the drafts still wait for a command.
            if status == RestStatus::Refused && state.status == RestStatus::Anonymous {
                return;
            }
            state.status = status;
            state.reason = Some(format!("{error:#}"));
        }
    }

    /// Hold the answers of Gerrit for a change, ssh and REST, as if the
    /// server had given them: a test asks no network.
    #[cfg(test)]
    pub async fn hold_gerrit(&self, change: gerrit::Change, comments: Vec<RestComment>) {
        self.gerrit_threads
            .lock()
            .await
            .insert(change.number, Some(comments));
        self.gerrit_answers
            .lock()
            .await
            .insert(change.id.clone(), Some(change));
    }

    /// Hold what REST allows, with no client: a test asks no network.
    #[cfg(test)]
    pub async fn hold_rest(&self, status: RestStatus) {
        *self.rest.lock().await = Some(RestState {
            client: None,
            status,
            reason: Some(format!("REST is {status:?} in this test")),
        });
    }

    /// The ids of the drafts of the reader on a change. `None` without an
    /// authorization, or when REST gives nothing: then nobody knows.
    pub async fn gerrit_drafts(&self, change: &gerrit::Change) -> Option<Vec<String>> {
        use std::sync::atomic::Ordering;

        if let Some(fed) = self.fed_for(change.number).await {
            return fed.drafts;
        }

        if let Some(known) = self.gerrit_drafts.lock().await.get(&change.number) {
            return known.clone();
        }
        // A send that ends during the call makes this list old: it is then
        // answered, and not kept.
        let generation = self.drafts_generation.load(Ordering::SeqCst);
        let state = self.gerrit_rest().await;
        let client = match (state.client, state.status) {
            (Some(client), RestStatus::Ok) => client,
            _ => return None,
        };
        let route = format!(
            "changes/{}~{}/drafts",
            rest::encode(&change.project),
            change.number
        );
        let found = match client.call("GET", &route, None).await {
            Ok(answer) => Some(threads::parse(&answer).into_iter().map(|c| c.id).collect()),
            Err(error) => {
                self.rest_failed(&error).await;
                None
            }
        };
        let mut cache = self.gerrit_drafts.lock().await;
        if self.drafts_generation.load(Ordering::SeqCst) == generation {
            cache.insert(change.number, found.clone());
        }
        found
    }

    /// True when Gerrit holds the version that the change carries now, so a
    /// reply sent now speaks of code that the reviewer can read.
    pub async fn gerrit_pushed(&self, key: &str) -> bool {
        let (Some(current), Some(change)) = (self.commit_of(key), self.gerrit_change(key).await)
        else {
            return false;
        };
        change.patch_sets.iter().any(|set| set.revision == current)
    }

    /// The remarks of a change over REST, with their ids and their state.
    /// `None` when REST gives nothing: the ssh answer then stands in.
    pub async fn gerrit_threads(&self, change: &gerrit::Change) -> Option<Vec<RestComment>> {
        if let Some(fed) = self.fed_for(change.number).await {
            return Some(fed.comments);
        }
        if let Some(known) = self.gerrit_threads.lock().await.get(&change.number) {
            return known.clone();
        }
        let state = self.gerrit_rest().await;
        let client = match (state.client, state.status) {
            (Some(client), RestStatus::Ok | RestStatus::Anonymous) => client,
            _ => return None,
        };
        let route = format!(
            "changes/{}~{}/comments",
            rest::encode(&change.project),
            change.number
        );
        let found = match client.call("GET", &route, None).await {
            Ok(answer) => Some(threads::parse(&answer)),
            Err(error) => {
                self.rest_failed(&error).await;
                None
            }
        };
        self.gerrit_threads
            .lock()
            .await
            .insert(change.number, found.clone());
        found
    }

    /// Build the draft of each staged remark of a change. See section 6.7
    /// of the design.
    ///
    /// `only` names the remarks; all the staged ones when it is `None`.
    async fn prepare_drafts(&self, key: &str, only: Option<&[String]>) -> Result<Prepared> {
        let change = self
            .gerrit_change(key)
            .await
            .context("Gerrit does not know this change")?;
        let all = self.store.load(key, "")?.comments;
        let staged: Vec<Comment> = all
            .iter()
            .filter(|c| comments::is_staged(c))
            .filter(|c| only.is_none_or(|ids| ids.contains(&c.id)))
            .map(|c| {
                // The draft names who wrote the text that goes out.
                let word = comments::last_word(c, &all);
                Comment {
                    body: word.body.clone(),
                    author: word.author,
                    agent_name: word.agent_name.clone(),
                    ..c.clone()
                }
            })
            .collect();

        let mut drafts = Vec::new();
        let mut failed = Vec::new();
        for comment in staged {
            let fail = |error: String| SendFailure {
                id: comment.id.clone(),
                error,
            };
            let number = comment.gerrit.as_ref().map_or(0, |g| g.patch_set);
            let Some(set) = change.patch_sets.iter().find(|s| s.number == number) else {
                failed.push(fail(format!("patch set {number} is not on Gerrit")));
                continue;
            };
            let base = match self.base_of(&set.revision, &Against::Parent).await {
                Ok(base) => base,
                Err(error) => {
                    failed.push(fail(format!("{error:#}")));
                    continue;
                }
            };
            let in_reply_to = match comments::gerrit_parent(&comment) {
                Some(thread) => Some(self.newest_of_thread(&change, thread).await),
                None => None,
            };
            let mut input = gerrit::draft::input(
                &self.git,
                &comment,
                &set.revision,
                &base,
                in_reply_to.as_deref(),
            )
            .await;
            if let Some(thread) = comments::gerrit_parent(&comment)
                && let Some(root) = self.root_path(&change, thread).await
            {
                gerrit::draft::at_root(&mut input, &root);
            }
            drafts.push(Draft {
                id: comment.id.clone(),
                patch_set: set.number,
                revision: set.revision.clone(),
                input,
            });
        }
        Ok(Prepared {
            change,
            drafts,
            failed,
        })
    }

    /// Send the staged remarks of a change to Gerrit, each as a draft. See
    /// section 5.8 of the design.
    ///
    /// Each remark is one draft, so one that Gerrit refuses holds back no
    /// other. `only` names the remarks to send; all the staged ones when it
    /// is `None`.
    pub async fn send_drafts(&self, key: &str, only: Option<&[String]>) -> Result<Sent> {
        let state = self.gerrit_rest().await;
        let client = match (state.client, state.status) {
            (Some(client), RestStatus::Ok) => client,
            _ => bail!(
                "{}",
                state
                    .reason
                    .unwrap_or_else(|| "Gerrit takes no draft from this run".to_owned())
            ),
        };
        let Prepared {
            change,
            drafts,
            failed,
        } = self.prepare_drafts(key, only).await?;

        let mut out = Sent {
            failed,
            ..Sent::default()
        };
        let mut sent = Vec::new();
        let mut refused: Option<String> = None;
        for draft in drafts {
            let fail = |error: String| SendFailure {
                id: draft.id.clone(),
                error,
            };
            if let Some(error) = &refused {
                out.failed.push(fail(error.clone()));
                continue;
            }
            // Every draft that left must reach `mark_sent`, or a retry
            // sends it twice.
            let route = format!(
                "changes/{}~{}/revisions/{}/drafts",
                rest::encode(&change.project),
                change.number,
                draft.revision
            );

            match client.call("PUT", &route, Some(&draft.input)).await {
                Ok(answer) => {
                    sent.push((draft.id.clone(), answer["id"].as_str().map(str::to_owned)));
                    out.sent.push(draft.id.clone());
                }
                Err(failed @ (rest::Failed::Refused(_) | rest::Failed::Unreachable(_))) => {
                    self.rest_failed(&failed).await;
                    let error = failed.to_string();
                    out.failed.push(fail(error.clone()));
                    refused = Some(error);
                }
                Err(error) => out.failed.push(fail(error.to_string())),
            }
        }

        comments::mark_sent(&self.store, key, &sent)?;
        self.drop_unstaged(key);
        self.drafts_changed(change.number).await;
        Ok(out)
    }

    /// The drafts of a change changed: the next read asks Gerrit again.
    async fn drafts_changed(&self, number: u64) {
        let mut drafts = self.gerrit_drafts.lock().await;
        self.drafts_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drafts.remove(&number);
    }

    /// Build the drafts that a Send hands to the agent, which creates them
    /// with its own tools for Gerrit. See section 6.10 of the design.
    ///
    /// `only` names the remarks; every staged one when it is `None`. Those
    /// that the agent holds already stay out unless `again` says that the
    /// reader hands them again: a page that missed the hand must not hand
    /// them twice.
    pub async fn prepare_hand(
        &self,
        key: &str,
        only: Option<&[String]>,
        again: bool,
    ) -> Result<Handing> {
        let pending = if again {
            std::collections::HashSet::new()
        } else {
            self.pending_ids()
        };
        let ids: Vec<String> = only
            .map_or_else(|| self.staged_ids(key), <[String]>::to_vec)
            .into_iter()
            .filter(|id| !pending.contains(id))
            .collect();
        let Prepared { drafts, failed, .. } = self.prepare_drafts(key, Some(&ids)).await?;
        Ok(Handing {
            key: key.to_owned(),
            drafts,
            failed,
        })
    }

    /// Hand the drafts to the agent. Nothing leaves here: the remarks stay
    /// staged until the agent reports each one with `qreview sent`.
    pub fn hand(&self, handing: Handing) -> Sent {
        let mut handed = self.handed.lock().expect("the handed remarks are poisoned");
        let ids = handing.drafts.iter().map(|d| d.id.clone()).collect();
        for draft in handing.drafts {
            // A remark handed again is pending again: the agent may have
            // missed it.
            handed.insert(
                draft.id.clone(),
                Handed {
                    id: draft.id.clone(),
                    key: handing.key.clone(),
                    error: None,
                    draft,
                },
            );
        }
        Sent {
            sent: Vec::new(),
            failed: handing.failed,
            handed: ids,
        }
    }

    /// Build and hand the drafts of a change in one step.
    pub async fn hand_drafts(
        &self,
        key: &str,
        only: Option<&[String]>,
        again: bool,
    ) -> Result<Sent> {
        let handing = self.prepare_hand(key, only, again).await?;
        Ok(self.hand(handing))
    }

    /// The remarks that the agent holds and has not reported.
    fn pending_ids(&self) -> std::collections::HashSet<String> {
        let handed = self.handed.lock().expect("the handed remarks are poisoned");
        handed
            .values()
            .filter(|h| h.error.is_none())
            .map(|h| h.id.clone())
            .collect()
    }

    /// Drop the handed remarks of a change that are no longer staged: the
    /// reader took them back, or REST sent them. The agent must not send
    /// them. A store that cannot be read drops nothing.
    fn drop_unstaged(&self, key: &str) {
        let holds = self
            .handed
            .lock()
            .expect("the handed remarks are poisoned")
            .values()
            .any(|h| h.key == key);
        // Most runs hand nothing: spare them the read of the store.
        if !holds {
            return;
        }
        let Ok(staged) = self.try_staged_ids(key) else {
            return;
        };
        self.handed
            .lock()
            .expect("the handed remarks are poisoned")
            .retain(|id, h| h.key != key || staged.contains(id));
    }

    /// The remarks handed to the agent and not reported yet, or reported
    /// with an error, oldest change first.
    pub fn handed(&self) -> Vec<Handed> {
        let handed = self.handed.lock().expect("the handed remarks are poisoned");
        let mut out: Vec<Handed> = handed.values().cloned().collect();
        out.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// The drafts that the agent has to create for a change: those the
    /// reader handed it, as built at the hand, that it has not reported.
    pub async fn outbox(&self, key: &str) -> Result<Outbox> {
        self.drop_unstaged(key);
        let change = self
            .gerrit_change(key)
            .await
            .context("Gerrit does not know this change")?;
        let drafts = self
            .handed()
            .into_iter()
            .filter(|h| h.key == key && h.error.is_none())
            .map(|h| h.draft)
            .collect();
        Ok(Outbox {
            key: key.to_owned(),
            change: change.number,
            project: change.project.clone(),
            url: change.url.clone(),
            drafts,
        })
    }

    /// The agent reports a remark that the reader handed it: Gerrit holds
    /// it as the draft `draft`, or refused it with `error`.
    ///
    /// Only a handed remark is taken: the reader sends, from the page, and
    /// the agent only carries it.
    pub async fn agent_sent(
        &self,
        key: &str,
        id: &str,
        draft: Option<String>,
        error: Option<String>,
    ) -> Result<(), Unsent> {
        self.drop_unstaged(key);
        {
            let mut handed = self.handed.lock().expect("the handed remarks are poisoned");
            let Some(entry) = handed.get_mut(id).filter(|h| h.key == key) else {
                return Err(Unsent::NotHanded(format!(
                    "{id} is not waiting for the agent: the reader did not hand it, or it \
                     was reported or taken back already"
                )));
            };
            if let Some(error) = error {
                entry.error = Some(error);
                return Ok(());
            }
        }
        // Still handed if the store fails: the agent can report it again.
        let marked = comments::mark_sent(&self.store, key, &[(id.to_owned(), draft.clone())])
            .map_err(|error| Unsent::Store(error.context(format!("cannot mark {id} sent"))))?;
        self.handed
            .lock()
            .expect("the handed remarks are poisoned")
            .remove(id);
        if marked.is_empty() {
            // Taken back or sent over REST while the agent reported it.
            return Err(Unsent::NotHanded(format!(
                "{id} was taken back or sent another way while you reported it: the \
                 draft you created stays on Gerrit"
            )));
        }
        if let Some(change) = self.gerrit_change(key).await {
            if let Some(draft) = draft
                && let Some(fed) = self.fed.lock().await.get_mut(&change.number)
                && let Some(drafts) = fed.drafts.as_mut()
            {
                // The agent read the drafts before it wrote this one.
                drafts.push(draft);
            }
            self.drafts_changed(change.number).await;
        }
        Ok(())
    }

    /// Keep the comments of Gerrit that the agent read on a change with its
    /// own credentials. `comments` and `drafts` take the shape of `GET
    /// …/comments` and `GET …/drafts`, or a list of comments that each
    /// name their `path`. Answers how many comments it kept.
    ///
    /// They stand in for the anonymous read until the agent feeds the change
    /// again. Credentials that work always win.
    pub async fn feed(
        &self,
        key: &str,
        comments: &serde_json::Value,
        drafts: Option<&serde_json::Value>,
    ) -> Result<usize> {
        let change = self
            .gerrit_change(key)
            .await
            .context("Gerrit does not know this change")?;
        let comments = threads::parse_any(comments);
        let count = comments.len();
        let drafts = drafts.map(|d| threads::parse_any(d).into_iter().map(|c| c.id).collect());
        self.fed
            .lock()
            .await
            .insert(change.number, Fed { comments, drafts });
        self.gerrit_threads.lock().await.remove(&change.number);
        self.drafts_changed(change.number).await;
        Ok(count)
    }

    /// What the agent fed for a change, when REST gives less: no
    /// authorization, or one that Gerrit refused.
    async fn fed_for(&self, number: u64) -> Option<Fed> {
        let fed = self.fed.lock().await.get(&number).cloned()?;
        (self.gerrit_rest().await.status != RestStatus::Ok).then_some(fed)
    }

    /// The threads of Gerrit on a change, with the replies written here.
    /// `None` when REST gives nothing: then no thread can be answered.
    pub async fn gerrit_threads_of(&self, key: &str) -> Option<Vec<crate::model::GerritThread>> {
        let change = self.gerrit_change(key).await?;
        let found = self.gerrit_threads(&change).await?;
        let drafts = self.gerrit_drafts(&change).await;
        let posted = gerrit::posted::of_rest(&self.git, &change, &found).await;
        let ours: Vec<Comment> = self
            .store
            .load(key, "")
            .map(|file| file.comments)
            .unwrap_or_default();

        let account = match self.gerrit_rest().await.client {
            Some(rest) => rest.account().await,
            None => None,
        };
        let same = |a: &str, b: &str| !a.is_empty() && a.eq_ignore_ascii_case(b);
        let mine = |id: &str| {
            found
                .iter()
                .find(|c| c.id == id)
                .and_then(|c| c.author.as_ref())
                .is_some_and(|who| {
                    self.user_email
                        .as_deref()
                        .is_some_and(|email| same(&who.email, email))
                        || account.as_ref().is_some_and(|me| {
                            same(&who.email, &me.email) || same(&who.username, &me.username)
                        })
                })
        };

        let mut out: Vec<crate::model::GerritThread> = Vec::new();
        for item in posted {
            let wire = item.wire;
            if let Some(thread) = out.iter_mut().find(|t| t.id == wire.thread) {
                thread.comments.push(wire);
                continue;
            }
            let side = item
                .placeable
                .anchor
                .as_ref()
                .map_or(crate::store::model::Side::New, |a| a.side);
            out.push(crate::model::GerritThread {
                id: wire.thread.clone(),
                patch_set: wire.patch_set,
                commit: item.placeable.commit,
                file: wire.file.clone(),
                side,
                line: wire.line,
                unresolved: false,
                waits: false,
                done: false,
                comments: vec![wire],
                replies: Vec::new(),
            });
        }
        for thread in &mut out {
            // In the order of the dates, which `parse` already gave.
            thread.unresolved = thread
                .comments
                .last()
                .is_some_and(|c| c.unresolved == Some(true));
            thread.waits =
                thread.unresolved && thread.comments.last().is_some_and(|c| !mine(&c.id));
            thread.replies = ours
                .iter()
                .filter(|c| comments::gerrit_parent(c) == Some(thread.id.as_str()))
                .cloned()
                .collect();
            thread
                .replies
                .sort_by(|a, b| a.created_at.cmp(&b.created_at));
            // A resolving reply counts until Gerrit holds it: once
            // published or deleted there, Gerrit says what the thread is.
            thread.done = thread.replies.iter().any(|c| {
                c.gerrit.as_ref().is_some_and(|g| {
                    g.resolve
                        && match (&g.state, g.id.as_deref()) {
                            (crate::store::model::Outbox::Sent, Some(id)) => {
                                !found.iter().any(|posted| posted.id == id)
                                    && drafts.as_ref().is_none_or(|d| d.iter().any(|d| d == id))
                            }
                            _ => true,
                        }
                })
            });
        }
        Some(out)
    }

    /// The file of the comment that opens a thread of Gerrit, as Gerrit
    /// gave it.
    async fn root_path(&self, change: &gerrit::Change, thread: &str) -> Option<String> {
        self.gerrit_threads(change)
            .await?
            .into_iter()
            .find(|c| c.id == thread)
            .map(|c| c.path)
    }

    /// The newest comment of a thread of Gerrit, which a reply answers so
    /// that Gerrit shows it last. The first one when REST gives nothing.
    async fn newest_of_thread(&self, change: &gerrit::Change, thread: &str) -> String {
        let Some(found) = self.gerrit_threads(change).await else {
            return thread.to_owned();
        };
        let roots = threads::roots(&found);
        found
            .iter()
            .filter(|c| roots.get(&c.id).map(String::as_str) == Some(thread))
            .max_by(|a, b| a.updated.cmp(&b.updated))
            .map_or_else(|| thread.to_owned(), |c| c.id.clone())
    }

    /// The changes of the series that hold a remark staged for Gerrit.
    pub fn staged_keys(&self) -> Vec<String> {
        self.series
            .changes
            .iter()
            .filter(|change| {
                self.store
                    .load(&change.key, "")
                    .is_ok_and(|file| file.comments.iter().any(comments::is_staged))
            })
            .map(|change| change.key.clone())
            .collect()
    }

    /// The remarks of a change that wait for Send.
    pub fn staged_ids(&self, key: &str) -> Vec<String> {
        self.try_staged_ids(key).unwrap_or_default()
    }

    fn try_staged_ids(&self, key: &str) -> Result<Vec<String>> {
        Ok(self
            .store
            .load(key, "")?
            .comments
            .into_iter()
            .filter(comments::is_staged)
            .map(|c| c.id)
            .collect())
    }

    /// What Gerrit calls a change, when the server knows it.
    pub async fn gerrit_change(&self, key: &str) -> Option<gerrit::Change> {
        let rev = self.commit_of(key)?;
        let info = commit::info(&self.git, &rev).await.ok()?;

        self.ask_gerrit(&info).await
    }

    async fn has_commit(&self, rev: &str) -> bool {
        let call = ["cat-file", "-e", &format!("{rev}^{{commit}}")];

        // A commit this clone holds, it keeps. One it does not can arrive
        // with a fetch, and a failed call is never kept, so the answer is
        // asked again until it is yes.
        match commit::is_object_name(rev) {
            true => self.git.text_of_object(&call).await.is_ok(),
            false => self.git.text(&call).await.is_ok(),
        }
    }

    /// Fetch one Gerrit patch set into this clone.
    ///
    /// The only write this tool makes to the repository, and only when the
    /// reader asks for it.
    pub async fn fetch_patch_set(&self, key: &str, number: usize) -> Result<PatchSet> {
        let sets = self.patch_sets(key).await?;
        let set = sets
            .into_iter()
            .find(|set| set.number == number)
            .with_context(|| format!("change {key} has no patch set {number}"))?;

        if set.available {
            return Ok(set);
        }
        let git_ref = set
            .gerrit_ref
            .clone()
            .with_context(|| format!("patch set {number} is not on Gerrit"))?;

        let _busy = crate::trace::wait(format!("Gerrit: git fetch {git_ref}"));
        self.git.text(&["fetch", "origin", &git_ref]).await?;

        let info = commit::info(&self.git, &set.commit).await?;
        Ok(PatchSet {
            parent: info.parents.first().cloned(),
            created_at: info.date,
            subject: info.subject,
            available: true,
            ..set
        })
    }

    /// The commit of a patch set, or of the change when none is named.
    pub async fn target_of(&self, key: &str, patch_set: Option<usize>) -> Result<String> {
        let rev = self
            .commit_of(key)
            .with_context(|| format!("no change {key} in the series"))?;

        let Some(number) = patch_set else {
            return Ok(rev);
        };

        self.patch_sets(key)
            .await?
            .into_iter()
            .find(|set| set.number == number)
            .map(|set| set.commit)
            .with_context(|| format!("change {key} has no patch set {number}"))
    }

    async fn count_patch_sets(&mut self) {
        let keys: Vec<_> = self
            .series
            .changes
            .iter()
            .map(|c| (c.key.clone(), c.commit.clone()))
            .collect();

        // Which changes are worth asking the server about. Asking costs a
        // round trip, and a change that cannot have a second version is not
        // worth one.
        let asked: Vec<_> = keys
            .iter()
            .filter(|(key, commit)| {
                !self.prevs.is_empty() || !self.reviewed_versions(key, commit).is_empty()
            })
            .map(|(key, _)| key.clone())
            .collect();

        self.prime_gerrit(&asked).await;

        let mut counts = Vec::with_capacity(keys.len());
        for (key, _) in &keys {
            if !asked.contains(key) {
                counts.push(1);
                continue;
            }
            counts.push(self.patch_sets(key).await.map(|s| s.len()).unwrap_or(1));
        }
        for (change, count) in self.series.changes.iter_mut().zip(counts) {
            change.patch_set_count = count;
        }
    }

    /// Ask Gerrit about a set of changes at once, and keep every answer.
    ///
    /// The series is asked for in a few batches that run together, not one
    /// query per change. Every change asked about is written into the
    /// answers, the ones the server never heard of as `None`, so nothing
    /// below asks a second time.
    pub async fn prime_gerrit(&self, keys: &[String]) {
        let Some(coords) = self.gerrit.as_ref() else {
            return;
        };

        let mut wanted = Vec::new();
        for key in keys {
            let Some(rev) = self.commit_of(key) else {
                continue;
            };
            let Ok(info) = commit::info(&self.git, &rev).await else {
                continue;
            };
            if let Some(change_id) = info.change_id() {
                wanted.push((change_id.to_owned(), info.hash.clone()));
            }
        }

        let mut answers = self.gerrit_answers.lock().await;
        wanted.retain(|(id, _)| !answers.contains_key(id));
        if wanted.is_empty() {
            return;
        }

        let ids: Vec<&str> = wanted.iter().map(|(id, _)| id.as_str()).collect();
        let commits: std::collections::HashMap<&str, &str> = wanted
            .iter()
            .map(|(id, commit)| (id.as_str(), commit.as_str()))
            .collect();
        for (batch, found) in gerrit::query_series(coords, &ids).await {
            let found = match found {
                Ok(found) => found,
                // The server said no. It may still answer about one change
                // at a time, so nothing is written down and the reader who
                // opens a change asks again for that one.
                Err(gerrit::Failed::Refused(error)) => {
                    eprintln!("qreview: {error}");
                    continue;
                }
                // Nothing answered. Asking once per change would only make
                // the reader wait once per change, so the answer is no for
                // the whole batch.
                Err(gerrit::Failed::Unreachable(error)) => {
                    eprintln!("qreview: {error}");
                    for id in batch {
                        answers.insert((*id).to_owned(), None);
                    }
                    continue;
                }
            };
            for id in batch {
                let answer = gerrit::pick(&found, id, commits[id]).cloned();
                answers.insert((*id).to_owned(), answer);
            }
        }
    }

    /// The review of a change: its own remarks, and the ones written on the
    /// versions the reflog links to it.
    ///
    /// A change with no `Change-Id` is a new key at every amend, so the
    /// round before it sits under the key of a commit nothing points at. The
    /// remarks are read here rather than moved: the store keeps every file
    /// where it is, and nothing is rewritten on a guess.
    ///
    /// Read only. A write goes to the store under the key of the change it
    /// is written on, never through this.
    pub fn comments(&self, key: &str, subject: &str) -> Result<ChangeFile> {
        let mut file = comments::read(&self.store, key, subject)?;

        for commit in self.linked.get(key).into_iter().flatten() {
            let Ok(older) = comments::read(&self.store, &format!("sha-{commit}"), "") else {
                continue;
            };
            file.comments.extend(older.comments);
        }
        Ok(file)
    }

    /// Write a comment on a change.
    pub async fn add_comment(&self, key: &str, new: NewComment) -> Result<Comment> {
        let change = self
            .series
            .changes
            .iter()
            .find(|c| c.key == key)
            .map(|c| (c.commit.clone(), c.subject.clone()));

        let (rev, subject) = match change {
            Some(pair) => pair,
            None => {
                let commit = self
                    .commit_of(key)
                    .with_context(|| format!("no change {key} in the series"))?;
                let info = commit::info(&self.git, &commit).await?;
                (commit, info.subject)
            }
        };
        let base = self.base_of(&rev, &Against::Parent).await?;
        let gerrit_thread = match new
            .parent
            .as_deref()
            .and_then(|p| p.strip_prefix(comments::GERRIT_PARENT))
        {
            Some(id) => Some(self.gerrit_thread(key, id).await?),
            None => None,
        };

        Target {
            store: &self.store,
            git: &self.git,
            rev: &rev,
            base: &base,
            key,
            subject: &subject,
            // One patch set until M5 adds the rest.
            patch_set: 1,
            // Only a stage asks Gerrit: a plain remark must not wait on it.
            on_gerrit: match new.gerrit {
                Some(_) => self.gerrit_patch_set(key, &rev).await,
                None => None,
            },
            gerrit_thread,
        }
        .add(new)
        .await
    }

    /// The thread of Gerrit that holds the comment `id`, with its place.
    pub async fn gerrit_thread(&self, key: &str, id: &str) -> Result<comments::GerritThread> {
        let change = self
            .gerrit_change(key)
            .await
            .context("Gerrit does not know this change")?;
        let found = self
            .gerrit_threads(&change)
            .await
            .context("Gerrit gave no thread: its REST API does not answer")?;
        let roots = threads::roots(&found);
        let root = roots
            .get(id)
            .and_then(|root| found.iter().find(|c| &c.id == root))
            .with_context(|| format!("no thread {id} on Gerrit for this change"))?;

        let placed = gerrit::posted::of_rest(&self.git, &change, std::slice::from_ref(root))
            .await
            .pop()
            .with_context(|| format!("patch set {} is not on Gerrit", root.patch_set))?;
        Ok(comments::GerritThread {
            id: root.id.clone(),
            patch_set: root.patch_set,
            commit: placed.placeable.commit,
            scope: placed.placeable.scope,
            anchor: placed.placeable.anchor,
        })
    }

    /// Mark a change read, or unread.
    pub fn mark_reviewed(&mut self, key: &str, reviewed: bool) -> Result<()> {
        let subject = self
            .series
            .changes
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.subject.clone())
            .unwrap_or_default();

        comments::mark(&self.store, key, &subject, reviewed)?;
        if let Some(change) = self.series.changes.iter_mut().find(|c| c.key == key) {
            change.reviewed = reviewed;
        }
        Ok(())
    }

    pub async fn edit_comment(&self, key: &str, id: &str, edit: EditComment) -> Result<Comment> {
        let current = self.commit_of(key).unwrap_or_default();
        // A draft deleted on Gerrit can be staged again: it left nothing
        // there. See section 5.8 of the design.
        if matches!(edit.gerrit, Some(Some(_))) && self.deleted_on_gerrit(key, id).await {
            comments::forget_sent(&self.store, key, id)?;
        }
        // Only a stage asks Gerrit: an edit of the text must not wait on it.
        let on_gerrit = match edit.gerrit {
            Some(Some(_)) => self.gerrit_patch_set(key, &current).await,
            _ => None,
        };
        let edited = comments::edit(&self.store, key, (&current, on_gerrit), id, edit);
        self.drop_unstaged(key);
        edited
    }

    /// True when a remark was sent, and Gerrit holds it neither as a draft
    /// nor as a published comment.
    async fn deleted_on_gerrit(&self, key: &str, id: &str) -> bool {
        let Ok(file) = self.store.load(key, "") else {
            return false;
        };
        let Some(draft) = file
            .comments
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.gerrit.as_ref())
            .filter(|g| g.state == crate::store::model::Outbox::Sent)
            .and_then(|g| g.id.clone())
        else {
            return false;
        };
        let Some(change) = self.gerrit_change(key).await else {
            return false;
        };
        let (Some(drafts), Some(published)) = (
            self.gerrit_drafts(&change).await,
            self.gerrit_threads(&change).await,
        ) else {
            return false;
        };
        !drafts.contains(&draft) && !published.iter().any(|c| c.id == draft)
    }

    /// The patch set of Gerrit that a version of a change is, when Gerrit
    /// holds it. A remark goes to Gerrit on that patch set.
    pub async fn gerrit_patch_set(&self, key: &str, commit: &str) -> Option<usize> {
        let sets = self.patch_sets(key).await.ok()?;

        sets.iter()
            .find(|set| set.commit == commit && set.gerrit_ref.is_some())
            .map(|set| set.number)
    }

    pub fn delete_comment(&self, key: &str, id: &str, by: Author) -> Result<usize> {
        let deleted = comments::delete(&self.store, key, id, by);
        self.drop_unstaged(key);
        deleted
    }

    /// The commits a merge brings in.
    pub async fn merge_list(&self, rev: &str) -> Result<Vec<crate::git::commit::CommitInfo>> {
        let info = commit::info(&self.git, rev).await?;

        merge::merge_list(&self.git, &info).await
    }

    /// Who wrote the lines of the file on the left of a diff.
    ///
    /// The left is what the change is read against: its parent, another
    /// version of it, or a parent of a merge. That is the code the change
    /// works on, and the lines it adds are its own.
    ///
    /// The blame comes in two parts. See `BlamePart`.
    pub async fn blame(
        &self,
        rev: &str,
        path: &str,
        against: &Against,
        how: &diff::How,
        part: BlamePart,
    ) -> Result<Blame> {
        if commitmsg::is(path) {
            return Ok(Blame::default());
        }
        // The auto-merge and the empty tree are trees. Blame reads history,
        // and a tree has none.
        let base = self.base_of(rev, against).await?;
        if !self.is_commit(&base).await {
            return Ok(Blame::default());
        }

        let old = self
            .entries(&base, rev, how)
            .await?
            .into_iter()
            .find(|e| e.path == path)
            .and_then(|e| e.old_path)
            .unwrap_or_else(|| path.to_owned());
        // A file the change adds has no left side.
        let spec = format!("{base}:{old}");
        if self
            .git
            .text_of_object(&["cat-file", "-e", &spec])
            .await
            .is_err()
        {
            return Ok(Blame::default());
        }

        let floor = self.blame_floor(&base).await;
        let runs = match (part, floor) {
            (BlamePart::Recent, None) => Vec::new(),
            (BlamePart::Recent, Some(floor)) => {
                let recent = git_blame::of_file(&self.git, &base, Some(&floor), &old).await?;
                let boundary = recent.boundary;
                recent
                    .runs
                    .into_iter()
                    .filter(|run| !boundary.contains(&run.commit))
                    .collect()
            }
            (BlamePart::Whole, None) => {
                git_blame::of_file(&self.git, &base, None, &old).await?.runs
            }
            (BlamePart::Whole, Some(floor)) => {
                let recent = git_blame::of_file(&self.git, &base, Some(&floor), &old).await?;
                let mut below = std::collections::HashMap::new();
                for run in &recent.runs {
                    let key = (run.commit.clone(), run.path.clone());
                    if recent.boundary.contains(&run.commit) && !below.contains_key(&key) {
                        let older = git_blame::of_file(&self.git, &key.0, None, &key.1).await?;
                        below.insert(key, older.runs);
                    }
                }
                git_blame::compose(recent, &below)
            }
        };

        let mut order: Vec<&str> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for run in &runs {
            if seen.insert(run.commit.as_str()) {
                order.push(&run.commit);
            }
        }
        if order.is_empty() {
            return Ok(Blame::default());
        }

        let mut call = vec!["--no-walk=unsorted"];
        call.extend(order.iter().copied());
        let infos: std::collections::HashMap<String, commit::CommitInfo> =
            commit::range(&self.git, &call)
                .await?
                .into_iter()
                .map(|info| (info.hash.clone(), info))
                .collect();

        let commits = order
            .into_iter()
            .filter_map(|sha| {
                let info = infos.get(sha)?;
                let mine: Vec<&git_blame::Run> =
                    runs.iter().filter(|run| run.commit == sha).collect();

                Some(BlameCommit {
                    commit: info.hash.clone(),
                    author: info.author.clone(),
                    email: info.email.clone(),
                    date: info.date.clone(),
                    message: info.message.clone(),
                    path: mine.first().map(|run| run.path.clone()).unwrap_or_default(),
                    ranges: mine
                        .iter()
                        .map(|run| BlameRange {
                            start: run.start,
                            end: run.start + run.count - 1,
                            origin: run.origin,
                        })
                        .collect(),
                })
            })
            .collect();

        Ok(Blame { commits })
    }

    /// Where the blame of a left side stops at first: the commit under the
    /// series.
    ///
    /// Every change of the series shares it, so the blame of the history
    /// under the series runs once per file for the run. `None` when the left
    /// side is not above it: a blame of that left side is the history alone.
    async fn blame_floor(&self, left: &str) -> Option<String> {
        let floor = self.series.boundary.commit.as_ref()?;
        if floor == left {
            return None;
        }
        self.git
            .text_of_object(&["merge-base", "--is-ancestor", floor, left])
            .await
            .ok()?;

        Some(floor.clone())
    }

    /// The page on Gerrit of each commit that the server holds.
    ///
    /// A commit that the server does not hold is absent. Each query asks
    /// about at most `PAGES_PER_QUERY` commits, and each answer is kept for
    /// the run, the ones that found nothing included.
    pub async fn gerrit_pages(
        &self,
        commits: &[String],
    ) -> std::collections::HashMap<String, String> {
        let Some(coords) = self.gerrit.as_ref() else {
            return std::collections::HashMap::new();
        };

        // The lock is not held during a query. A file with a few commits must
        // not wait behind one with thousands.
        let mut wanted: Vec<String> = {
            let known = self.gerrit_pages.lock().await;
            commits
                .iter()
                .filter(|commit| !known.contains_key(*commit))
                .cloned()
                .collect()
        };
        wanted.sort_unstable();
        wanted.dedup();

        for chunk in wanted.chunks(PAGES_PER_QUERY) {
            let asked: Vec<&str> = chunk.iter().map(String::as_str).collect();
            match gerrit::query_commits(coords, &asked).await {
                Ok(found) => {
                    let mut known = self.gerrit_pages.lock().await;
                    for commit in chunk {
                        known.insert(commit.clone(), gerrit::url_of(&found, commit));
                    }
                }
                // The server said no. Nothing is written down, so the next
                // file asks again.
                Err(gerrit::Failed::Refused(error)) => {
                    eprintln!("qreview: {error}");
                    break;
                }
                // Nothing answered in time. That says nothing about the
                // commits, so none is written down: the next request that
                // names them asks again. The other groups would wait as long.
                Err(gerrit::Failed::Unreachable(error)) => {
                    eprintln!("qreview: {error}");
                    break;
                }
            }
        }

        let known = self.gerrit_pages.lock().await;
        commits
            .iter()
            .filter_map(|commit| {
                let url = known.get(commit)?.clone()?;
                Some((commit.clone(), url))
            })
            .collect()
    }

    async fn is_commit(&self, rev: &str) -> bool {
        let call = ["cat-file", "-t", rev];
        let kind = match commit::is_object_name(rev) {
            true => self.git.text_of_object(&call).await,
            false => self.git.text(&call).await,
        };

        kind.is_ok_and(|kind| kind.trim() == "commit")
    }
}

/// The versions declared before a commit, the newest first.
///
/// The chain is bounded: a store edited by hand could hold a loop, and a
/// loop must not hang the session.
pub fn declared_versions(store: &Store, commit: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = commit.to_owned();

    while let Some(previous) = store.version(&at).and_then(|v| v.previous_version) {
        if previous == commit || out.contains(&previous) || out.len() >= 100 {
            break;
        }
        out.push(previous.clone());
        at = previous;
    }
    out
}

/// The deepest line each side of a diff shows, old first.
///
/// A row of the old side is a removal, and every other row belongs to the
/// new one. Nothing below these two lines is painted.
fn last_lines(file: &FileDiff) -> (usize, usize) {
    let mut old = 0;
    let mut new = 0;

    for hunk in &file.hunks {
        for row in &hunk.rows {
            match row.kind {
                RowKind::Remove => old = old.max(row.old_line.unwrap_or(0)),
                _ => new = new.max(row.new_line.unwrap_or(0)),
            }
        }
    }
    (old, new)
}

/// Where the Gerrit server is, when the remote names one.
async fn coords_of(git: &Git, rev: &str, branch: Option<&str>) -> Option<Coordinates> {
    gerrit::coords::of_repo(git, rev, branch).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Languages;
    use crate::model::LineCount;
    use crate::series::Options;
    use crate::testutil::{build_repo, commit};

    /// The file list is kept for the run, and every reader gets its own copy.
    ///
    /// `files` fills in the language of each entry and, between two patch
    /// sets, drops the rows the rebase brought. A cache that handed out the
    /// stored list itself would keep those edits and answer the next reader
    /// with them.
    #[tokio::test]
    async fn the_kept_file_list_is_the_same_on_the_second_read() {
        let repo = build_repo(&[
            commit("before").file("src/a.c", "int a;\n"),
            commit("after")
                .file("src/a.c", "int b;\n")
                .file("src/new.py", "x = 1\n"),
        ])
        .await;

        let mut langs = Languages::new();
        langs.extend(&std::collections::HashMap::from([(
            "c".to_owned(),
            "c".to_owned(),
        )]));
        let session = Session::open(repo.path(), &Options::new(), langs)
            .await
            .unwrap();

        let head = session.series.head.clone();
        let how = diff::How::default();
        let first = session.files(&head, &Against::Parent, &how).await.unwrap();
        let second = session.files(&head, &Against::Parent, &how).await.unwrap();

        assert_eq!(first.len(), 2, "{first:?}");
        assert_eq!(first, second);
        assert!(
            first.iter().any(|entry| entry.language == "c"),
            "the reader gets the language: {first:?}"
        );

        let base = session.base_of(&head, &Against::Parent).await.unwrap();
        let kept = session.entries(&base, &head, &how).await.unwrap();
        assert!(
            kept.iter().all(|entry| entry.language.is_empty()),
            "the kept list must carry nothing a reader added: {kept:?}"
        );
    }

    /// A session on a change that Gerrit holds as `12321`, with REST in
    /// the state given and no client.
    async fn held(repo: &crate::testutil::Repo, rest: RestStatus) -> Session {
        let store = Store::at(repo.path().join(".qreview-test").as_path());
        let session = Session::with(
            repo.path(),
            &Options {
                gerrit: false,
                ..Options::new()
            },
            Languages::new(),
            Arc::new(Highlighter::new()),
            Some(store),
        )
        .await
        .unwrap();
        let change = repo.on_gerrit("Ifeed", 12321, "HEAD").await;
        session.hold_gerrit(change, Vec::new()).await;
        session.hold_rest(rest).await;
        session
    }

    /// Stage a remark for Gerrit on line 1 of `a.c` of the change of `held`.
    async fn stage(session: &Session, body: &str) -> Comment {
        let new = serde_json::json!({
            "scope": "line", "file": "a.c", "side": "new", "startLine": 1,
            "endLine": 1, "body": body, "gerrit": {}
        });
        session
            .add_comment("Ifeed", serde_json::from_value(new).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_threads_the_agent_feeds_stand_in_for_an_anonymous_read() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n2\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        let comments = serde_json::json!({
            "a.c": [{ "id": "g1", "patch_set": 1, "line": 2, "message": "Why?",
                      "author": { "name": "Jane" }, "unresolved": true, "updated": "1" }]
        });
        let drafts = serde_json::json!([{ "path": "a.c", "id": "d0", "updated": "2" }]);

        let kept = session
            .feed("Ifeed", &comments, Some(&drafts))
            .await
            .unwrap();

        assert_eq!(kept, 1);
        let threads = session.gerrit_threads_of("Ifeed").await.unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].id, "g1");
        assert!(threads[0].waits, "{threads:?}");
        let change = session.gerrit_change("Ifeed").await.unwrap();
        assert_eq!(
            session.gerrit_drafts(&change).await,
            Some(vec!["d0".to_owned()])
        );
        assert!(session.feed("Inone", &comments, None).await.is_err());

        // A draft that the agent creates joins the drafts it read.
        stage(&session, "Name it.").await;
        let handed = session
            .hand_drafts("Ifeed", None, false)
            .await
            .unwrap()
            .handed;
        assert_eq!(handed.len(), 1);
        session
            .agent_sent("Ifeed", &handed[0], Some("d1".to_owned()), None)
            .await
            .unwrap();
        assert_eq!(
            session.gerrit_drafts(&change).await,
            Some(vec!["d0".to_owned(), "d1".to_owned()])
        );
        assert!(
            matches!(
                session.agent_sent("Ifeed", &handed[0], None, None).await,
                Err(Unsent::NotHanded(_))
            ),
            "a remark is reported once"
        );
    }

    #[tokio::test]
    async fn a_remark_the_store_cannot_mark_sent_stays_handed() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        stage(&session, "Name it.").await;
        let id = session
            .hand_drafts("Ifeed", None, false)
            .await
            .unwrap()
            .handed[0]
            .clone();
        // A directory where the store writes its temporary file: root
        // ignores a mode, not this.
        let temp = repo.path().join(".qreview-test/changes/Ifeed.json.tmp");
        std::fs::create_dir(&temp).unwrap();
        let reported = session
            .agent_sent("Ifeed", &id, Some("d1".to_owned()), None)
            .await;
        std::fs::remove_dir(&temp).unwrap();

        assert!(matches!(reported, Err(Unsent::Store(_))), "{reported:?}");
        assert_eq!(session.handed().len(), 1, "the agent can report it again");
        session
            .agent_sent("Ifeed", &id, Some("d1".to_owned()), None)
            .await
            .unwrap();
        assert!(session.handed().is_empty());
    }

    #[tokio::test]
    async fn the_agent_gets_the_text_that_the_reader_sent() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        let remark = stage(&session, "Name it.").await;
        session.hand_drafts("Ifeed", None, false).await.unwrap();

        // Written after the click, before the agent waits.
        session
            .edit_comment(
                "Ifeed",
                &remark.id,
                serde_json::from_value(serde_json::json!({ "body": "Rename it." })).unwrap(),
            )
            .await
            .unwrap();

        let outbox = session.outbox("Ifeed").await.unwrap();
        assert_eq!(outbox.drafts.len(), 1);
        assert_eq!(outbox.drafts[0].input["message"], "Name it.");
    }

    #[tokio::test]
    async fn a_remark_taken_back_after_send_does_not_reach_the_agent() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        let remark = stage(&session, "Name it.").await;
        session.hand_drafts("Ifeed", None, false).await.unwrap();

        session
            .edit_comment(
                "Ifeed",
                &remark.id,
                serde_json::from_value(serde_json::json!({ "gerrit": null })).unwrap(),
            )
            .await
            .unwrap();

        let outbox = session.outbox("Ifeed").await.unwrap();
        assert!(outbox.drafts.is_empty(), "{:?}", outbox.drafts);
        assert!(session.handed().is_empty());
    }

    #[tokio::test]
    async fn the_agent_cannot_report_a_remark_that_rest_sent() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        stage(&session, "Name it.").await;
        let id = session
            .hand_drafts("Ifeed", None, false)
            .await
            .unwrap()
            .handed[0]
            .clone();

        // Credentials work now, and Send again went over REST.
        comments::mark_sent(
            &session.store,
            "Ifeed",
            &[(id.clone(), Some("r1".to_owned()))],
        )
        .unwrap();

        let late = session
            .agent_sent("Ifeed", &id, Some("other".to_owned()), None)
            .await;
        assert!(matches!(late, Err(Unsent::NotHanded(_))), "{late:?}");
        let stored = session.store.load("Ifeed", "").unwrap().comments;
        assert_eq!(stored[0].gerrit.as_ref().unwrap().id.as_deref(), Some("r1"));
    }

    #[tokio::test]
    async fn a_remark_taken_back_and_staged_again_goes_with_its_new_text() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Anonymous).await;
        let remark = stage(&session, "Old text.").await;
        session.hand_drafts("Ifeed", None, false).await.unwrap();
        for edit in [
            serde_json::json!({ "gerrit": null }),
            serde_json::json!({ "body": "New text." }),
            serde_json::json!({ "gerrit": {} }),
        ] {
            session
                .edit_comment("Ifeed", &remark.id, serde_json::from_value(edit).unwrap())
                .await
                .unwrap();
        }

        let sent = session.hand_drafts("Ifeed", None, false).await.unwrap();

        assert_eq!(sent.handed, std::slice::from_ref(&remark.id));
        let outbox = session.outbox("Ifeed").await.unwrap();
        assert_eq!(outbox.drafts[0].input["message"], "New text.");
    }

    #[tokio::test]
    async fn credentials_win_over_what_the_agent_feeds() {
        let repo = build_repo(&[commit("feed").file("a.c", "1\n").change_id("Ifeed")]).await;
        let session = held(&repo, RestStatus::Ok).await;
        let comments = serde_json::json!([{ "path": "a.c", "id": "g1", "line": 1 }]);

        session.feed("Ifeed", &comments, None).await.unwrap();

        // The test holds no client: REST answers nothing, and the feed is
        // not read in its place.
        assert!(session.gerrit_threads_of("Ifeed").await.is_none());
    }

    #[tokio::test]
    async fn a_change_rebased_by_the_reader_is_the_readers_own() {
        let repo = build_repo(&[
            commit("mine").file("a.txt", "1\n"),
            commit("theirs")
                .file("a.txt", "2\n")
                .author("Other Person", "other@example.com"),
        ])
        .await;
        // The reader takes the series over: the author stays, the reader
        // becomes the committer.
        repo.git(&["commit", "--amend", "--no-edit"]).await;

        let session = Session::open(repo.path(), &Options::new(), Languages::new())
            .await
            .unwrap();

        let head = &session.series.changes[0];
        assert_eq!(head.author, "Other Person");
        assert!(head.own, "{head:?}");
    }

    #[tokio::test]
    async fn a_change_committed_by_somebody_else_is_not_the_readers_own() {
        let repo = build_repo(&[
            commit("mine").file("a.txt", "1\n"),
            commit("theirs")
                .file("a.txt", "2\n")
                .author("Other Person", "other@example.com"),
        ])
        .await;

        let session = Session::open(repo.path(), &Options::new(), Languages::new())
            .await
            .unwrap();

        let head = &session.series.changes[0];
        assert_eq!(head.subject, "theirs");
        assert!(!head.own, "{head:?}");
        let mine = session.series.changes.iter().find(|c| c.subject == "mine");
        assert!(mine.is_none_or(|c| c.own), "{mine:?}");
    }

    #[tokio::test]
    async fn every_change_of_the_series_carries_its_line_counts() {
        let repo = build_repo(&[
            commit("one").file("a.txt", "1\n"),
            commit("two").file("a.txt", "2\n3\n"),
        ])
        .await;
        std::fs::write(repo.path().join("a.txt"), "2\n3\n4\n").unwrap();

        let session = Session::open(repo.path(), &Options::new(), Languages::new())
            .await
            .unwrap();

        let lines: Vec<_> = session.series.changes.iter().map(|c| c.lines).collect();
        let count = |added, removed| Some(LineCount { added, removed });
        // The work that is not committed first, then the commits.
        assert_eq!(lines, vec![count(1, 0), count(2, 1), count(1, 0)]);
    }

    /// A diff paints the file only as far as its hunks reach. The lines the
    /// reader opens afterwards must still carry their colors, and the parse
    /// must carry the state of the lines above them.
    #[tokio::test]
    async fn the_lines_opened_after_the_diff_are_painted_too() {
        let mut before = String::from("int a = 0;\n");
        let mut after = String::from("int a = 1;\n");
        for text in [&mut before, &mut after] {
            for number in 2..30 {
                text.push_str(&format!("int x{number};\n"));
            }
            text.push_str("/* a comment\n   that runs on\n   and on */\n");
        }

        let repo = build_repo(&[
            commit("before").file("a.c", &before),
            commit("after").file("a.c", &after),
        ])
        .await;
        let session = Session::open(repo.path(), &Options::new(), Languages::new())
            .await
            .unwrap();
        let head = session.series.head.clone();

        // The hunk stops around line 11, well above the comment.
        session
            .diff(&head, "a.c", &Against::Parent, &diff::How::default())
            .await
            .unwrap()
            .expect("the change touches the file");

        let rows = session.lines(&head, "a.c", 30, 32).await.unwrap();
        let classes: Vec<&str> = rows[1].tokens.iter().map(|s| s.cls.as_str()).collect();

        assert_eq!(rows[1].text, "   that runs on");
        assert!(
            classes.iter().any(|cls| cls.starts_with("tok-comment")),
            "the comment opened on the line above: {classes:?}"
        );
    }
}
