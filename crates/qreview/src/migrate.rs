//! A new version, declared, and its threads moved onto it.
//!
//! An agent that amends a commit knows which commit replaced which. It says
//! so, and the threads of the old version follow their lines into the new
//! one. See `roadmap/design.md` section 5.6.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::comments::{self, NewComment};
use crate::git::commit;
use crate::linemap::{self, FileMap};
use crate::session::{Against, Session};
use crate::store::model::{Anchor, Author, Comment, Move, Scope, Side, Version};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub from: String,
    /// `HEAD` when it is missing.
    #[serde(default)]
    pub to: Option<String>,
    /// Threads to close, with a Done reply of the agent.
    #[serde(default)]
    pub done: Vec<String>,
    /// Threads to ask the reader about.
    #[serde(default)]
    pub blocked: Vec<Blocked>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Blocked {
    pub id: String,
    pub body: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub from: String,
    pub to: String,
    /// The last version of the chain of `from`, which `to` now follows.
    /// Absent when `from` had no next version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// The change the threads were kept under before the move.
    pub from_key: String,
    /// The change the threads now belong to.
    pub key: String,
    pub moved: Vec<Moved>,
    /// The ids of the replies written for `done` and `blocked`.
    pub replies: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub id: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    /// The new version changed the line the remark was about.
    pub touched: bool,
}

/// Declare `to` the next version of `from`, and move the threads.
pub async fn run(session: &mut Session, request: Request) -> Result<Outcome> {
    let from = resolve(session, &request.from).await?;
    let to = resolve(session, request.to.as_deref().unwrap_or("HEAD")).await?;
    if from == to {
        bail!("--from and --to name the same commit, {}", short(&from));
    }

    // The agent amended a moment ago. The series must hold the new commit.
    session.refresh().await?;
    let key = session
        .series
        .changes
        .iter()
        .find(|c| c.commit == to)
        .map(|c| c.key.clone())
        .with_context(|| {
            format!(
                "{} is not in the series under review. Check the range qreview was started on",
                short(&to)
            )
        })?;

    let new_info = commit::info(&session.git, &to).await?;
    let old_info = commit::info(&session.git, &from).await?;
    // A dropped next version stays a patch set: Gerrit never removes one,
    // and adds the new one after the last.
    let lock = session.store.lock()?;
    let last = last_version(session, &from, &to);
    drop(lock);
    let last_info = if last == from {
        old_info.clone()
    } else {
        commit::info(&session.git, &last).await?
    };
    for (sha, info) in [(&from, &old_info), (&last, &last_info)] {
        if let (Some(old), Some(new)) = (info.change_id(), new_info.change_id())
            && old != new
        {
            bail!(
                "{} carries the Change-Id {old} and {} carries {new}: they are two changes",
                short(sha),
                short(&to)
            );
        }
    }

    let lock = session.store.lock()?;
    let last_version = session.store.version(&last).unwrap_or_default();
    let new_version = session.store.version(&to).unwrap_or_default();
    // Another migration may have linked the chain since it was walked.
    if let Some(next) = last_version.next_version.as_deref()
        && next != to
    {
        bail!(
            "Run the migration again: {} got the next version {} meanwhile",
            short(&last),
            short(next)
        );
    }

    let now = now();
    session.store.save_version(
        &last,
        &Version {
            next_version: Some(to.clone()),
            declared_at: now.clone(),
            ..last_version
        },
    )?;
    session.store.save_version(
        &to,
        &Version {
            previous_version: Some(last.clone()),
            declared_at: now.clone(),
            ..new_version
        },
    )?;
    drop(lock);
    session.link_versions().await;

    let mut moved = move_threads(session, &last, &to, &last_info.key(), &key, &now).await?;
    if last != from {
        // The threads written on `from` after its next version was dropped.
        moved.extend(move_threads(session, &from, &to, &old_info.key(), &key, &now).await?);
    }

    let mut replies = Vec::new();
    for id in &request.done {
        let reply = agent_reply(id, "Done", Some(true), false);
        replies.push(session.add_comment(&key, reply).await?.id);
    }
    for asked in &request.blocked {
        let reply = agent_reply(&asked.id, &asked.body, None, true);
        replies.push(session.add_comment(&key, reply).await?.id);
    }

    Ok(Outcome {
        from_key: old_info.key(),
        after: (last != from).then_some(last),
        from,
        to,
        key,
        moved,
        replies,
    })
}

/// The last version of the chain that starts at `from`: the commit that
/// `to` follows. A chain that already reaches `to` stops before it, so a
/// migration run twice links the same two commits.
fn last_version(session: &Session, from: &str, to: &str) -> String {
    let mut at = from.to_owned();
    let mut seen = std::collections::HashSet::from([at.clone()]);
    while let Some(next) = session.store.version(&at).and_then(|v| v.next_version) {
        // A loop in the store must not hang the migration.
        if next == to || !seen.insert(next.clone()) {
            break;
        }
        at = next;
    }
    at
}

/// Move every thread of `from` to the key of `to`, each remark on its new
/// line, its old place kept in `moves`.
async fn move_threads(
    session: &Session,
    from: &str,
    to: &str,
    old_key: &str,
    new_key: &str,
    now: &str,
) -> Result<Vec<Moved>> {
    let sets = session.patch_sets(new_key).await.unwrap_or_default();
    let patch_set = sets.last().map_or(1, |s| s.number);
    let old_base = session.base_of(from, &Against::Parent).await?;
    let new_base = session.base_of(to, &Against::Parent).await?;

    let source = session.store.load(old_key, "")?;
    let remarks: Vec<String> = source
        .comments
        .iter()
        // A remark for Gerrit belongs to its patch set of Gerrit, which
        // the new version is not yet. See section 5.8 of the design.
        .filter(|c| c.is_remark() && c.commit == from && !c.is_for_gerrit())
        .map(|c| c.id.clone())
        .collect();
    let in_thread = |c: &Comment| {
        remarks.contains(&c.id) || c.parent.as_ref().is_some_and(|p| remarks.contains(p))
    };

    let mut placed: Vec<Comment> = source
        .comments
        .iter()
        .filter(|c| remarks.contains(&c.id))
        .cloned()
        .collect();
    let mut moved = Vec::new();
    for comment in &mut placed {
        let pair = Pair {
            session,
            from,
            to,
            old_base: &old_base,
            new_base: &new_base,
        };
        let (scope, anchor, touched) = pair.place(comment).await;
        comment.moves.push(Move {
            commit: from.to_owned(),
            anchor: comment.anchor.take(),
            moved_at: now.to_owned(),
        });
        comment.commit = to.to_owned();
        comment.patch_set = patch_set;
        comment.scope = scope;
        moved.push(Moved {
            id: comment.id.clone(),
            file: anchor.as_ref().map(|a| a.file.clone()),
            line: anchor.as_ref().and_then(|a| a.start_line),
            touched,
        });
        comment.anchor = anchor;
    }

    // The places took git, so the file is read again under the lock: a
    // reply written meanwhile by another server moves with its thread.
    let _lock = session.store.lock()?;
    let mut source = session.store.load(old_key, "")?;
    let leaving: Vec<Comment> = source
        .comments
        .iter()
        .filter(|c| in_thread(c))
        .map(|c| {
            placed
                .iter()
                .find(|p| p.id == c.id)
                .cloned()
                .unwrap_or_else(|| c.clone())
        })
        .collect();

    // The new key is written first. A failure between the two writes
    // leaves a thread in both places, never in neither.
    if old_key == new_key {
        source.comments.retain(|c| !in_thread(c));
        source.comments.extend(leaving);
        session.store.save(&source)?;
    } else {
        let subject = session
            .series
            .changes
            .iter()
            .find(|c| c.key == new_key)
            .map(|c| c.subject.clone())
            .unwrap_or_default();
        let mut target = session.store.load(new_key, &subject)?;
        target.comments.extend(leaving);
        session.store.save(&target)?;
        source.comments.retain(|c| !in_thread(c));
        session.store.save(&source)?;
    }
    Ok(moved)
}

/// The two versions a remark moves between.
struct Pair<'a> {
    session: &'a Session,
    from: &'a str,
    to: &'a str,
    old_base: &'a str,
    new_base: &'a str,
}

impl Pair<'_> {
    /// The new scope, anchor and touched flag of a remark.
    async fn place(&self, comment: &Comment) -> (Scope, Option<Anchor>, bool) {
        let Some(anchor) = comment.anchor.as_ref() else {
            return (comment.scope, None, false);
        };
        let (old_rev, new_rev) = match anchor.side {
            Side::New => (self.from, self.to),
            Side::Old => (self.old_base, self.new_base),
        };

        let map = self.map_of(old_rev, new_rev, &anchor.file).await;
        let Some(map) = map else {
            // The file is gone. The commit message is the nearest true
            // place left, as section 5.4 says.
            let fallback = self
                .anchor(Scope::File, crate::commitmsg::PATH, Side::New, None, anchor)
                .await;
            return (Scope::File, fallback, true);
        };

        let (lines, touched) = match anchor.start_line {
            Some(start) => {
                let mapped = map.map(start);
                let length = anchor.end_line.unwrap_or(start).saturating_sub(start);
                (Some((mapped.line, mapped.line + length)), mapped.touched)
            }
            None => (None, false),
        };
        let fresh = self
            .anchor(comment.scope, &map.path, anchor.side, lines, anchor)
            .await;
        (comment.scope, fresh, touched)
    }

    async fn map_of(&self, old_rev: &str, new_rev: &str, file: &str) -> Option<FileMap> {
        let git = &self.session.git;
        if crate::commitmsg::is(file) {
            let old = crate::commitmsg::text(git, old_rev)
                .await
                .unwrap_or_default();
            let new = crate::commitmsg::text(git, new_rev)
                .await
                .unwrap_or_default();
            return Some(linemap::of_texts(file, &old, &new));
        }
        // A map that git cannot make leaves the line where it was, rather
        // than losing the remark.
        match linemap::of_file(git, old_rev, new_rev, file).await {
            Ok(map) => map,
            Err(_) => Some(linemap::of_texts(file, "", "")),
        }
    }

    /// An anchor on the new version, read again so the next move can find
    /// it, with the characters as they were written.
    async fn anchor(
        &self,
        scope: Scope,
        file: &str,
        side: Side,
        lines: Option<(usize, usize)>,
        was: &Anchor,
    ) -> Option<Anchor> {
        let new = NewComment {
            scope,
            file: Some(file.to_owned()),
            side: Some(side),
            start_line: lines.map(|l| l.0),
            end_line: lines.map(|l| l.1),
            start_char: lines.and(was.start_char),
            end_char: lines.and(was.end_char),
            body: String::new(),
            author: Author::Agent,
            agent_name: None,
            parent: None,
            done: None,
            blocked: false,
            ask: false,
            gerrit: None,
        };
        comments::anchor_of(&self.session.git, self.to, self.new_base, &new)
            .await
            .ok()
    }
}

/// A place in a file, as the page keeps an unfinished remark.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub file: String,
    pub side: Side,
    pub line: Option<usize>,
}

/// Where places of `from` stand in `to`, by the line map that moves the
/// threads. `None` for a place whose file the new version deleted.
///
/// The page asks this for the remarks it holds unsaved, which the server
/// never sees: a migrate cannot move them itself.
pub async fn map_places(
    session: &Session,
    from: &str,
    to: &str,
    places: &[Place],
) -> Result<Vec<Option<Place>>> {
    let from = resolve(session, from).await?;
    let to = resolve(session, to).await?;
    let old_base = session.base_of(&from, &Against::Parent).await?;
    let new_base = session.base_of(&to, &Against::Parent).await?;
    let pair = Pair {
        session,
        from: &from,
        to: &to,
        old_base: &old_base,
        new_base: &new_base,
    };

    let mut out = Vec::with_capacity(places.len());
    for place in places {
        let (old_rev, new_rev) = match place.side {
            Side::New => (pair.from, pair.to),
            Side::Old => (pair.old_base, pair.new_base),
        };
        let mapped = pair
            .map_of(old_rev, new_rev, &place.file)
            .await
            .map(|map| Place {
                line: place.line.map(|line| map.map(line).line),
                file: map.path,
                side: place.side,
            });
        out.push(mapped);
    }
    Ok(out)
}

fn agent_reply(parent: &str, body: &str, done: Option<bool>, blocked: bool) -> NewComment {
    NewComment {
        scope: Scope::Line,
        file: None,
        side: None,
        start_line: None,
        end_line: None,
        start_char: None,
        end_char: None,
        body: body.to_owned(),
        author: Author::Agent,
        agent_name: None,
        parent: Some(parent.to_owned()),
        done,
        blocked,
        ask: false,
        gerrit: None,
    }
}

async fn resolve(session: &Session, rev: &str) -> Result<String> {
    let found = session
        .git
        .text(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])
        .await
        .ok()
        .map(|out| out.trim().to_owned())
        .filter(|sha| !sha.is_empty());

    found.with_context(|| format!("{rev} names no commit of this repository"))
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Languages;
    use crate::series::Options;
    use crate::store::Store;
    use crate::testutil::{Repo, build_repo, commit};

    async fn session_of(repo: &Repo) -> Session {
        let store = Store::at(repo.path().join(".qreview-test").as_path());
        let opts = Options {
            gerrit: false,
            worktree: false,
            ..Options::new()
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

    /// Rewrite a file and amend the last commit, the way an agent fixes it.
    async fn amend(repo: &Repo, file: &str, text: &str, message: &str) -> String {
        std::fs::write(repo.path().join(file), text).unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "-q", "-m", message]).await;
        repo.sha("HEAD").await
    }

    fn remark(file: &str, line: usize, body: &str) -> NewComment {
        NewComment {
            scope: Scope::Line,
            file: Some(file.to_owned()),
            side: Some(Side::New),
            start_line: Some(line),
            end_line: Some(line),
            start_char: None,
            end_char: None,
            body: body.to_owned(),
            author: Author::Reader,
            agent_name: None,
            parent: None,
            done: None,
            blocked: false,
            ask: false,
            gerrit: None,
        }
    }

    fn request(from: &str) -> Request {
        Request {
            from: from.to_owned(),
            to: None,
            done: Vec::new(),
            blocked: Vec::new(),
        }
    }

    async fn two_versions() -> (Repo, Session, String, String) {
        let repo = build_repo(&[
            commit("first").file("a.c", "one\n"),
            commit("work: a change").file("a.c", "one\ntwo\nthree\n"),
        ])
        .await;
        let session = session_of(&repo).await;
        let old = repo.sha("HEAD").await;
        let key = format!("sha-{old}");
        session
            .add_comment(&key, remark("a.c", 3, "three is wrong"))
            .await
            .unwrap();
        (repo, session, old, key)
    }

    #[tokio::test]
    async fn a_declared_version_takes_the_threads_with_no_change_id() {
        let (repo, mut session, old, old_key) = two_versions().await;
        let new = amend(&repo, "a.c", "one\nzero\ntwo\nthree\n", "work: a change").await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        assert_eq!(outcome.key, format!("sha-{new}"));
        assert_eq!(outcome.moved.len(), 1);
        assert_eq!(outcome.moved[0].line, Some(4), "a line added above");
        assert!(!outcome.moved[0].touched);

        let moved = &session.store.load(&outcome.key, "").unwrap().comments[0];
        assert_eq!(moved.commit, new);
        assert_eq!(moved.body, "three is wrong");
        assert_eq!(moved.moves.len(), 1, "the old place is kept");
        assert_eq!(moved.moves[0].commit, old);
        assert_eq!(moved.moves[0].anchor.as_ref().unwrap().start_line, Some(3));
        assert!(
            session
                .store
                .load(&old_key, "")
                .unwrap()
                .comments
                .is_empty(),
            "nothing is left behind"
        );
    }

    #[tokio::test]
    async fn a_remark_for_gerrit_stays_on_its_patch_set() {
        let (repo, mut session, old, old_key) = two_versions().await;
        let mut file = session.store.load(&old_key, "").unwrap();
        file.comments[0].gerrit = Some(crate::store::model::Gerrit {
            state: crate::store::model::Outbox::Staged,
            patch_set: 2,
            resolve: false,
            id: None,
            sent_at: None,
        });
        session.store.save(&file).unwrap();
        amend(&repo, "a.c", "one\nzero\ntwo\nthree\n", "work: a change").await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        assert!(outcome.moved.is_empty());
        let kept = &session.store.load(&old_key, "").unwrap().comments[0];
        assert_eq!(kept.commit, old);
        assert!(kept.moves.is_empty());
    }

    #[tokio::test]
    async fn the_link_is_written_on_both_commits_and_makes_a_patch_set() {
        let (repo, mut session, old, _) = two_versions().await;
        let new = amend(&repo, "a.c", "one\ntwo\nTHREE\n", "work: a change").await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        let back = session.store.version(&new).unwrap();
        let forth = session.store.version(&old).unwrap();
        assert_eq!(back.previous_version.as_deref(), Some(old.as_str()));
        assert_eq!(forth.next_version.as_deref(), Some(new.as_str()));
        assert!(outcome.moved[0].touched, "the line itself changed");

        let sets = session.patch_sets(&outcome.key).await.unwrap();
        let commits: Vec<_> = sets.iter().map(|s| s.commit.as_str()).collect();
        assert!(commits.contains(&old.as_str()), "{commits:?}");
        assert_eq!(sets.last().unwrap().commit, new);
    }

    #[tokio::test]
    async fn done_and_blocked_reply_as_the_agent_on_the_new_version() {
        let (repo, mut session, old, _) = two_versions().await;
        let id = session
            .store
            .load(&format!("sha-{old}"), "")
            .unwrap()
            .comments[0]
            .id
            .clone();
        amend(&repo, "a.c", "one\ntwo\n3\n", "work: a change").await;

        let outcome = run(
            &mut session,
            Request {
                done: vec![id.clone()],
                ..request(&old)
            },
        )
        .await
        .unwrap();

        let file = session.store.load(&outcome.key, "").unwrap();
        let remark = file.comments.iter().find(|c| c.id == id).unwrap();
        let reply = file
            .comments
            .iter()
            .find(|c| c.parent.as_deref() == Some(id.as_str()))
            .unwrap();
        assert!(remark.done);
        assert_eq!(reply.author, Author::Agent);
        assert_eq!(outcome.replies, std::slice::from_ref(&reply.id));
    }

    #[tokio::test]
    async fn a_remark_on_a_deleted_file_goes_to_the_commit_message() {
        let (repo, mut session, old, _) = two_versions().await;
        std::fs::remove_file(repo.path().join("a.c")).unwrap();
        repo.git(&["add", "-A"]).await;
        repo.git(&["commit", "--amend", "-q", "-m", "work: a change"])
            .await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        assert_eq!(
            outcome.moved[0].file.as_deref(),
            Some(crate::commitmsg::PATH)
        );
        let moved = &session.store.load(&outcome.key, "").unwrap().comments[0];
        assert_eq!(moved.scope, Scope::File);
        assert_eq!(moved.body, "three is wrong", "never dropped");
    }

    #[tokio::test]
    async fn an_unsaved_place_follows_its_line_and_knows_its_old_key() {
        let repo = build_repo(&[
            commit("first").file("a.c", "one\n"),
            commit("work: a change")
                .file("a.c", "one\ntwo\nthree\n")
                .file("b.c", "gone\n"),
        ])
        .await;
        let mut session = session_of(&repo).await;
        let old = repo.sha("HEAD").await;
        std::fs::remove_file(repo.path().join("b.c")).unwrap();
        let new = amend(&repo, "a.c", "one\nzero\ntwo\nthree\n", "work: a change").await;

        let outcome = run(&mut session, request(&old)).await.unwrap();
        assert_eq!(outcome.from_key, format!("sha-{old}"));

        let at = |file: &str, side, line| Place {
            file: file.to_owned(),
            side,
            line,
        };
        let mapped = map_places(
            &session,
            &old,
            &new,
            &[
                at("a.c", Side::New, Some(2)),
                at("a.c", Side::Old, Some(1)),
                at("a.c", Side::New, None),
                at("b.c", Side::New, Some(1)),
            ],
        )
        .await
        .unwrap();

        assert_eq!(mapped[0], Some(at("a.c", Side::New, Some(3))));
        assert_eq!(mapped[1], Some(at("a.c", Side::Old, Some(1))));
        assert_eq!(mapped[2], Some(at("a.c", Side::New, None)));
        assert_eq!(mapped[3], None, "a deleted file has no place left");
    }

    /// Issue #57. The reader dropped the next version and amended the old
    /// commit again. Gerrit keeps every patch set and adds the new one after
    /// the last, so the new version follows the dropped one.
    #[tokio::test]
    async fn a_new_version_follows_the_last_version_of_the_chain() {
        let (repo, mut session, old, _) = two_versions().await;
        let dropped = amend(&repo, "a.c", "one\ntwo\n3\n", "work: a change").await;
        run(&mut session, request(&old)).await.unwrap();
        repo.git(&["reset", "-q", "--hard", &old]).await;
        session.refresh().await.unwrap();
        session
            .add_comment(&format!("sha-{old}"), remark("a.c", 1, "one too"))
            .await
            .unwrap();
        let new = amend(&repo, "a.c", "zero\none\ntwo\nthree\n", "work: a change").await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        assert_eq!(outcome.from, old);
        assert_eq!(outcome.after.as_deref(), Some(dropped.as_str()));
        let version = |sha: &str| session.store.version(sha).unwrap();
        assert_eq!(
            version(&old).next_version.as_deref(),
            Some(dropped.as_str())
        );
        assert_eq!(
            version(&dropped).next_version.as_deref(),
            Some(new.as_str())
        );
        assert_eq!(
            version(&new).previous_version.as_deref(),
            Some(dropped.as_str())
        );

        let sets = session.patch_sets(&outcome.key).await.unwrap();
        let commits: Vec<_> = sets.iter().map(|s| s.commit.as_str()).collect();
        assert_eq!(commits, [old.as_str(), dropped.as_str(), new.as_str()]);

        // The thread that went to the dropped version goes on, and the one
        // written on the old commit since comes along.
        let file = session.store.load(&outcome.key, "").unwrap();
        let by_body = |body: &str| file.comments.iter().find(|c| c.body == body).unwrap();
        let went_on = by_body("three is wrong");
        assert_eq!(went_on.commit, new);
        let path: Vec<_> = went_on.moves.iter().map(|m| m.commit.as_str()).collect();
        assert_eq!(path, [old.as_str(), dropped.as_str()]);
        let came_along = by_body("one too");
        assert_eq!(came_along.commit, new);
        assert_eq!(came_along.anchor.as_ref().unwrap().start_line, Some(2));
        assert_eq!(came_along.moves.len(), 1);
    }

    #[tokio::test]
    async fn two_different_change_ids_are_refused() {
        let repo = build_repo(&[
            commit("first").file("a.c", "one\n"),
            commit("work: a change")
                .file("a.c", "two\n")
                .change_id("I1111111111111111111111111111111111111111"),
        ])
        .await;
        let mut session = session_of(&repo).await;
        let old = repo.sha("HEAD").await;
        amend(
            &repo,
            "a.c",
            "three\n",
            "work: a change\n\nChange-Id: I2222222222222222222222222222222222222222",
        )
        .await;

        let error = run(&mut session, request(&old)).await.unwrap_err();

        assert!(error.to_string().contains("two changes"), "{error}");
        assert_eq!(session.store.version(&old), None, "nothing is written");
    }

    #[tokio::test]
    async fn the_same_change_id_moves_the_threads_in_place() {
        let id = "I3333333333333333333333333333333333333333";
        let repo = build_repo(&[
            commit("first").file("a.c", "one\n"),
            commit("work: a change")
                .file("a.c", "one\ntwo\n")
                .change_id(id),
        ])
        .await;
        let mut session = session_of(&repo).await;
        let old = repo.sha("HEAD").await;
        session
            .add_comment(id, remark("a.c", 2, "two?"))
            .await
            .unwrap();
        let new = amend(
            &repo,
            "a.c",
            "zero\none\ntwo\n",
            &format!("work: a change\n\nChange-Id: {id}"),
        )
        .await;

        let outcome = run(&mut session, request(&old)).await.unwrap();

        assert_eq!(outcome.key, id);
        let file = session.store.load(id, "").unwrap();
        assert_eq!(file.comments.len(), 1);
        assert_eq!(file.comments[0].commit, new);
        assert_eq!(
            file.comments[0].anchor.as_ref().unwrap().start_line,
            Some(3)
        );
    }
}
