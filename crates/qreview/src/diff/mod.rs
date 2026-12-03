//! The diff of a change: which files, and what changed inside one.

pub mod parse;
pub mod words;

use std::collections::HashMap;

use anyhow::Result;

use crate::git::exec::Git;
use crate::model::{FileDiff, FileEntry, FileStatus, LineCount, Preview};

pub use parse::parse;

/// The tree of an empty commit. The base of a root commit, which has no
/// parent to diff against.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The options every diff call shares.
///
/// Rename and copy detection are on, and the algorithm comes from the local
/// configuration, so the tool agrees with what the terminal shows.
const DETECT: [&str; 4] = ["-r", "-M", "-C", "--find-copies-harder"];

/// Which whitespace the diff leaves out. The levels of Gerrit that git
/// can give: git has no option for whitespace at both ends only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IgnoreWs {
    #[default]
    None,
    /// The whitespace at the end of a line, `--ignore-space-at-eol`.
    Trailing,
    /// Every whitespace, `-w`.
    All,
}

impl IgnoreWs {
    /// The option of git, if any.
    pub fn flag(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Trailing => Some("--ignore-space-at-eol"),
            Self::All => Some("-w"),
        }
    }
}

/// A configuration from before the levels says `true` or `false`.
impl<'de> serde::Deserialize<'de> for IgnoreWs {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Old(bool),
            Level(String),
        }
        match Raw::deserialize(d)? {
            Raw::Old(true) => Ok(Self::All),
            Raw::Old(false) => Ok(Self::None),
            Raw::Level(level) => match level.as_str() {
                "none" => Ok(Self::None),
                "trailing" => Ok(Self::Trailing),
                "all" => Ok(Self::All),
                other => Err(serde::de::Error::custom(format!(
                    "unknown whitespace level {other:?}: use none, trailing or all"
                ))),
            },
        }
    }
}

/// How the reader wants the diff read.
#[derive(Clone, Copy, Debug)]
pub struct How {
    /// Lines of unchanged code kept around a change.
    pub context: usize,
    /// Leave out what differs only by spacing.
    pub ignore_ws: IgnoreWs,
    /// Colour the code.
    pub syntax: bool,
}

impl Default for How {
    fn default() -> Self {
        // Three lines is what git gives, and it is too few to judge a change.
        Self {
            context: 10,
            ignore_ws: IgnoreWs::None,
            syntax: true,
        }
    }
}

/// The file lists a run has already read, keyed by the pair of trees.
///
/// Rename and copy detection is the expensive half of a diff, and the answer
/// never moves: a commit is immutable, and the synthetic commit of the
/// working tree gets a new hash whenever the tree changes.
///
/// It is shared rather than owned, so the task that reads the series ahead of
/// the reader fills the same one, without holding the session.
#[derive(Default)]
pub struct FileLists {
    kept: std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<FileEntry>>>>,
}

impl FileLists {
    /// The files of a pair of trees, from what is kept or from git.
    ///
    /// Every caller gets its own copy, because a reader edits what it takes:
    /// the language of each entry is filled in, and between two patch sets
    /// the rows the rebase brought are dropped.
    pub async fn of(&self, git: &Git, base: &str, rev: &str, how: &How) -> Result<Vec<FileEntry>> {
        // Of the three options, only the whitespace changes which files differ.
        let key = format!("{base} {rev} {:?}", how.ignore_ws);

        if let Some(hit) = self.kept.lock().unwrap().get(&key) {
            crate::trace::note(|| format!("file list of {rev}, from the cache"));
            return Ok(hit.as_ref().clone());
        }

        let entries = files(git, base, rev, how).await?;
        self.kept
            .lock()
            .unwrap()
            .insert(key, std::sync::Arc::new(entries.clone()));

        Ok(entries)
    }

    /// How many lists are kept. What the read-ahead task is judged by.
    pub fn count(&self) -> usize {
        self.kept.lock().unwrap().len()
    }
}

/// The files a change touches, with the counts and no content.
///
/// One call, two output formats. `--raw` names the status of each file and
/// `--numstat` counts its lines, and git prints the raw block first. Asking
/// twice would run the rename and copy detection twice, and on a large
/// repository that pass alone costs about a second.
pub async fn files(git: &Git, base: &str, target: &str, how: &How) -> Result<Vec<FileEntry>> {
    let mut call: Vec<&str> = vec!["diff-tree"];
    call.extend_from_slice(&DETECT);
    call.extend(how.ignore_ws.flag());
    call.extend_from_slice(&["--raw", "--numstat", "-z", base, target]);

    Ok(parse_files(&git.text(&call).await?))
}

/// The lines each commit adds and removes against its first parent.
///
/// One `git log` for the whole batch, because the series pane shows a count
/// on every change. Renames are found and copies are not: the copy search
/// reads the whole tree, and this runs at every load. A merge prints no
/// diff, so the caller leaves it out.
pub async fn line_counts(git: &Git, commits: &[&str]) -> Result<HashMap<String, LineCount>> {
    if commits.is_empty() {
        return Ok(HashMap::new());
    }
    let mut call = vec![
        "log",
        "--no-walk=unsorted",
        "--root",
        "-M",
        "--numstat",
        "--format=%x1e%H",
    ];
    call.extend_from_slice(commits);
    call.push("--");

    Ok(parse_line_counts(&git.text_of_object(&call).await?))
}

/// `\x1e<hash>`, then one numstat line per file.
fn parse_line_counts(out: &str) -> HashMap<String, LineCount> {
    let mut counts = HashMap::new();

    for record in out.split('\x1e') {
        let mut lines = record.lines();
        let Some(hash) = lines.next().map(str::trim).filter(|h| !h.is_empty()) else {
            continue;
        };
        let mut count = LineCount::default();
        for line in lines {
            let mut parts = line.split('\t');
            // A binary file prints a dash, and has no lines to count.
            count.added += parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            count.removed += parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        }
        counts.insert(hash.to_owned(), count);
    }
    counts
}

/// The diff of one file. `None` when the change does not touch it.
///
/// One file at a time: a change of 200 files must not build 200 diffs to
/// show the first one.
pub async fn file(
    git: &Git,
    base: &str,
    target: &str,
    path: &str,
    old_path: Option<&str>,
    how: &How,
) -> Result<Option<FileDiff>> {
    let unified = format!("-U{}", how.context);
    let mut call: Vec<&str> = vec!["diff-tree", "-p", "--no-color", "--full-index", &unified];
    call.extend_from_slice(&DETECT);
    call.extend(how.ignore_ws.flag());
    call.extend_from_slice(&[base, target, "--", path]);
    // A rename is only visible when both sides are in the pathspec.
    if let Some(old) = old_path {
        call.push(old);
    }

    let patch = git.text(&call).await?;

    let started = crate::trace::start();
    let mut found = parse(&patch).into_iter().find(|f| f.file.path == path);
    crate::trace::since(started, || {
        format!("parse the patch of {path}, {} bytes", patch.len())
    });

    if let Some(diff) = found.as_mut() {
        let started = crate::trace::start();
        for hunk in &mut diff.hunks {
            words::mark(hunk);
        }
        crate::trace::since(started, || {
            format!("word diff of {path}, {} hunks", diff.hunks.len())
        });
    }
    Ok(found)
}

/// The raw block, then the numstat block, out of one `-z` stream.
fn parse_files(out: &str) -> Vec<FileEntry> {
    let mut fields = out.split('\0').filter(|f| !f.is_empty()).peekable();

    // A raw record opens with its mode and hash line, which starts with a
    // colon. The first field that does not is where the counts begin.
    let statuses = parse_raw(&mut fields);
    let mut entries = parse_numstat(&mut fields);

    for entry in &mut entries {
        if let Some(raw) = statuses.iter().find(|raw| raw.path == entry.path) {
            entry.status = raw.status;
            entry.old_path = raw.old_path.clone();
            if let Some((old, new)) = &raw.modes {
                entry.old_mode = Some(old.clone());
                entry.new_mode = Some(new.clone());
            }
        }
    }
    entries
}

/// One record of `--raw`.
struct Raw {
    status: FileStatus,
    old_path: Option<String>,
    path: String,
    /// The old and the new mode, when the change alters it.
    modes: Option<(String, String)>,
}

/// `:100644 100644 <sha> <sha> R100`, then the paths of that file.
fn parse_raw<'a>(fields: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>) -> Vec<Raw> {
    let mut out = Vec::new();

    while let Some(info) = fields.next_if(|field| field.starts_with(':')) {
        let mut words = info[1..].split(' ');
        let (old_mode, new_mode) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        // An added or a deleted file has a mode of zeros on the other side.
        let modes = (old_mode != new_mode && old_mode != "000000" && new_mode != "000000")
            .then(|| (old_mode.to_owned(), new_mode.to_owned()));
        // The status is the last word of the line, `R` and `C` with a score.
        let code = info.rsplit(' ').next().unwrap_or("");
        let status = match code.as_bytes().first() {
            Some(b'A') => FileStatus::Added,
            Some(b'D') => FileStatus::Deleted,
            Some(b'R') => FileStatus::Renamed,
            Some(b'C') => FileStatus::Copied,
            _ => FileStatus::Modified,
        };

        let first = fields.next().unwrap_or("").to_owned();
        let (old_path, path) = match status {
            FileStatus::Renamed | FileStatus::Copied => {
                (Some(first), fields.next().unwrap_or("").to_owned())
            }
            _ => (None, first),
        };
        out.push(Raw {
            status,
            old_path,
            path,
            modes,
        });
    }
    out
}

fn parse_numstat<'a>(
    fields: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> Vec<FileEntry> {
    let mut entries = Vec::new();

    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, '\t');
        let added = parts.next().unwrap_or("0");
        let removed = parts.next().unwrap_or("0");
        let path = parts.next().unwrap_or("");

        // A rename prints an empty path, then the old and the new one.
        let (old_path, path) = if path.is_empty() {
            let old = fields.next().unwrap_or("").to_owned();
            let new = fields.next().unwrap_or("").to_owned();
            (Some(old), new)
        } else {
            (None, path.to_owned())
        };

        // git prints a dash for both counts of a binary file.
        let binary = added == "-" || removed == "-";

        entries.push(FileEntry {
            preview: Preview::of(&path).map(|(preview, _)| preview),
            path,
            old_path,
            status: FileStatus::Modified,
            language: String::new(),
            binary,
            added: added.parse().unwrap_or(0),
            removed: removed.parse().unwrap_or(0),
            old_mode: None,
            new_mode: None,
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RowKind;
    use crate::testutil::{Repo, build_repo, commit};

    async fn two_commits(first: &[(&str, &str)], second: &[(&str, &str)]) -> Repo {
        let mut a = commit("before");
        for (path, content) in first {
            a = a.file(path, content);
        }
        let mut b = commit("after");
        for (path, content) in second {
            b = b.file(path, content);
        }
        build_repo(&[a, b]).await
    }

    async fn head_files(repo: &Repo) -> (Git, Vec<FileEntry>) {
        let git = Git::discover(repo.path()).await.unwrap();
        let entries = files(&git, "HEAD^", "HEAD", &How::default()).await.unwrap();

        (git, entries)
    }

    async fn head_diff(repo: &Repo, path: &str) -> FileDiff {
        let (git, entries) = head_files(repo).await;
        let old = entries
            .iter()
            .find(|e| e.path == path)
            .and_then(|e| e.old_path.clone());

        file(&git, "HEAD^", "HEAD", path, old.as_deref(), &How::default())
            .await
            .unwrap()
            .expect("the change must touch the file")
    }

    /// Gerrit shows the old and the new mode of a file, so a file whose
    /// only change is its mode has something to show.
    #[tokio::test]
    async fn a_change_of_mode_names_both_modes() {
        let repo = build_repo(&[
            commit("one")
                .file("run.sh", "echo hi\n")
                .file("b.txt", "b\n"),
            commit("two").file("b.txt", "B\n"),
        ])
        .await;
        repo.git(&["update-index", "--chmod=+x", "run.sh"]).await;
        repo.git(&["commit", "-q", "--amend", "--no-edit"]).await;

        let (_, entries) = head_files(&repo).await;
        let run = entries.iter().find(|e| e.path == "run.sh").unwrap();
        assert_eq!(run.old_mode.as_deref(), Some("100644"));
        assert_eq!(run.new_mode.as_deref(), Some("100755"));
        let other = entries.iter().find(|e| e.path == "b.txt").unwrap();
        assert_eq!(
            (other.old_mode.as_ref(), other.new_mode.as_ref()),
            (None, None)
        );

        let diff = head_diff(&repo, "run.sh").await;
        assert!(diff.hunks.is_empty());
        assert_eq!(diff.file.old_mode.as_deref(), Some("100644"));
        assert_eq!(diff.file.new_mode.as_deref(), Some("100755"));
    }

    /// Gerrit marks the whitespace at the end of an added line, and only
    /// there: a line that was already so is not the fault of the change.
    #[tokio::test]
    async fn an_added_line_says_where_its_trailing_whitespace_starts() {
        let repo = two_commits(
            &[("a.c", "old  \nkeep\n")],
            &[("a.c", "old  \nkeep\nnew = 1; \t\nclean\n")],
        )
        .await;

        let diff = head_diff(&repo, "a.c").await;
        let rows = &diff.hunks[0].rows;
        let at = |text: &str| rows.iter().find(|r| r.text.starts_with(text)).unwrap();
        assert_eq!(at("new").trailing, Some(8));
        assert_eq!(at("clean").trailing, None);
        assert_eq!(at("old").trailing, None, "a context line is not marked");
    }

    /// Gerrit's TRAILING level: spaces at the end go, a new indentation
    /// stays.
    #[tokio::test]
    async fn the_trailing_level_ignores_only_the_end_of_a_line() {
        let repo = two_commits(
            &[("end.c", "a\n"), ("lead.c", "b\n")],
            &[("end.c", "a  \n"), ("lead.c", "  b\n")],
        )
        .await;
        let git = Git::discover(repo.path()).await.unwrap();
        let listed = |level| {
            let git = &git;
            async move {
                let how = How {
                    ignore_ws: level,
                    ..How::default()
                };
                let files = files(git, "HEAD^", "HEAD", &how).await.unwrap();
                files.into_iter().map(|f| f.path).collect::<Vec<_>>()
            }
        };

        assert_eq!(listed(IgnoreWs::None).await, ["end.c", "lead.c"]);
        assert_eq!(listed(IgnoreWs::Trailing).await, ["lead.c"]);
        assert!(listed(IgnoreWs::All).await.is_empty());
    }

    #[tokio::test]
    async fn each_commit_counts_its_own_lines_against_its_parent() {
        let repo = build_repo(&[
            commit("root").file("a.txt", "1\n2\n3\n"),
            commit("edit").file("a.txt", "1\nTWO\n3\n4\n"),
            commit("rename")
                .file("b.txt", "1\nTWO\n3\n4\n")
                .delete("a.txt"),
        ])
        .await;
        let git = Git::discover(repo.path()).await.unwrap();
        let (root, edit, rename) = (
            repo.sha("HEAD~2").await,
            repo.sha("HEAD~1").await,
            repo.sha("HEAD").await,
        );

        let counts = line_counts(&git, &[&rename, &edit, &root]).await.unwrap();

        let count = |added, removed| LineCount { added, removed };
        assert_eq!(
            counts[&root],
            count(3, 0),
            "a root commit counts every line"
        );
        assert_eq!(counts[&edit], count(2, 1));
        // A rename alone moves no line.
        assert_eq!(counts[&rename], count(0, 0));
    }

    #[tokio::test]
    async fn a_modified_file_carries_its_rows_and_line_numbers() {
        let repo = two_commits(
            &[("a.txt", "one\ntwo\nthree\n")],
            &[("a.txt", "one\nTWO\nthree\n")],
        )
        .await;
        let diff = head_diff(&repo, "a.txt").await;

        assert_eq!(diff.file.status, FileStatus::Modified);
        assert_eq!((diff.file.added, diff.file.removed), (1, 1));
        assert_eq!(diff.hunks.len(), 1);

        let rows = &diff.hunks[0].rows;
        let shape: Vec<_> = rows.iter().map(|r| (r.kind, r.text.as_str())).collect();
        assert_eq!(
            shape,
            [
                (RowKind::Context, "one"),
                (RowKind::Remove, "two"),
                (RowKind::Add, "TWO"),
                (RowKind::Context, "three"),
            ]
        );

        assert_eq!((rows[0].old_line, rows[0].new_line), (Some(1), Some(1)));
        assert_eq!((rows[1].old_line, rows[1].new_line), (Some(2), None));
        assert_eq!((rows[2].old_line, rows[2].new_line), (None, Some(2)));
        assert_eq!((rows[3].old_line, rows[3].new_line), (Some(3), Some(3)));
    }

    #[tokio::test]
    async fn an_added_file_has_no_old_side() {
        let repo = two_commits(&[("a.txt", "a\n")], &[("b.txt", "new\n")]).await;
        let diff = head_diff(&repo, "b.txt").await;

        assert_eq!(diff.file.status, FileStatus::Added);
        assert_eq!(diff.file.old_path, None);
        assert_eq!((diff.file.added, diff.file.removed), (1, 0));
        assert!(diff.hunks[0].rows.iter().all(|r| r.kind == RowKind::Add));
    }

    #[tokio::test]
    async fn a_deleted_file_is_all_removals() {
        let repo = build_repo(&[
            commit("before").file("a.txt", "a\n").file("b.txt", "b\n"),
            commit("after").delete("b.txt").file("a.txt", "a2\n"),
        ])
        .await;
        let diff = head_diff(&repo, "b.txt").await;

        assert_eq!(diff.file.status, FileStatus::Deleted);
        assert!(diff.hunks[0].rows.iter().all(|r| r.kind == RowKind::Remove));
    }

    #[tokio::test]
    async fn a_rename_is_one_file_and_not_two() {
        let content = "one\ntwo\nthree\nfour\nfive\nsix\n";
        let repo = build_repo(&[
            commit("before").file("old.txt", content),
            commit("after").delete("old.txt").file("new.txt", content),
        ])
        .await;
        let (_, entries) = head_files(&repo).await;

        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].path, "new.txt");
        assert_eq!(entries[0].status, FileStatus::Renamed);
        assert_eq!(entries[0].old_path.as_deref(), Some("old.txt"));
    }

    /// The status of each file and the count of its lines come out of one
    /// call, as two blocks of the same stream. They are matched by path, so
    /// a change that renames one file and edits another must not swap them.
    #[tokio::test]
    async fn the_status_and_the_counts_land_on_the_right_file() {
        let content = "one\ntwo\nthree\nfour\nfive\nsix\n";
        let repo = build_repo(&[
            commit("before")
                .file("old.txt", content)
                .file("kept.txt", "a\n")
                .file("gone.txt", "g\n"),
            commit("after")
                .delete("old.txt")
                .delete("gone.txt")
                .file("new.txt", content)
                .file("kept.txt", "a\nb\n"),
        ])
        .await;
        let (_, entries) = head_files(&repo).await;

        let of = |path: &str| {
            entries
                .iter()
                .find(|e| e.path == path)
                .unwrap_or_else(|| panic!("{path} is not in {entries:?}"))
                .clone()
        };

        let renamed = of("new.txt");
        assert_eq!(renamed.status, FileStatus::Renamed);
        assert_eq!(renamed.old_path.as_deref(), Some("old.txt"));
        assert_eq!((renamed.added, renamed.removed), (0, 0));

        let kept = of("kept.txt");
        assert_eq!(kept.status, FileStatus::Modified);
        assert_eq!(kept.old_path, None);
        assert_eq!((kept.added, kept.removed), (1, 0));

        let gone = of("gone.txt");
        assert_eq!(gone.status, FileStatus::Deleted);
        assert_eq!((gone.added, gone.removed), (0, 1));
    }

    #[tokio::test]
    async fn a_copy_names_the_file_it_came_from() {
        let content = "one\ntwo\nthree\nfour\nfive\nsix\n";
        let repo = build_repo(&[
            commit("before").file("old.txt", content),
            commit("after").file("copy.txt", content),
        ])
        .await;
        let (_, entries) = head_files(&repo).await;
        let copy = entries.iter().find(|e| e.path == "copy.txt").unwrap();

        assert_eq!(copy.status, FileStatus::Copied);
        assert_eq!(copy.old_path.as_deref(), Some("old.txt"));
    }

    #[tokio::test]
    async fn a_binary_file_has_no_hunks() {
        let repo = two_commits(&[("a.txt", "a\n")], &[("blob.bin", "\0\u{1}\u{2}binary\0")]).await;
        let (_, entries) = head_files(&repo).await;
        let entry = entries.iter().find(|e| e.path == "blob.bin").unwrap();

        assert!(entry.binary);
        assert_eq!((entry.added, entry.removed), (0, 0));

        let diff = head_diff(&repo, "blob.bin").await;
        assert!(diff.file.binary);
        assert!(diff.hunks.is_empty());
    }

    #[tokio::test]
    async fn a_missing_trailing_newline_is_marked_on_the_row() {
        let repo = two_commits(&[("a.txt", "one\ntwo\n")], &[("a.txt", "one\ntwo")]).await;
        let diff = head_diff(&repo, "a.txt").await;
        let rows = &diff.hunks[0].rows;

        let removed = rows.iter().find(|r| r.kind == RowKind::Remove).unwrap();
        let added = rows.iter().find(|r| r.kind == RowKind::Add).unwrap();
        assert!(!removed.no_newline, "the old side ended with a newline");
        assert!(added.no_newline, "the new side does not");
    }

    #[tokio::test]
    async fn carriage_returns_stay_in_the_text() {
        let repo = two_commits(
            &[("a.txt", "one\r\ntwo\r\n")],
            &[("a.txt", "one\r\nTWO\r\n")],
        )
        .await;
        let diff = head_diff(&repo, "a.txt").await;
        let added = diff.hunks[0]
            .rows
            .iter()
            .find(|r| r.kind == RowKind::Add)
            .unwrap();

        assert_eq!(added.text, "TWO\r");
    }

    #[tokio::test]
    async fn an_empty_file_counts_nothing() {
        let repo = two_commits(&[("a.txt", "a\n")], &[("empty.txt", "")]).await;
        let (_, entries) = head_files(&repo).await;
        let entry = entries.iter().find(|e| e.path == "empty.txt").unwrap();

        assert_eq!(entry.status, FileStatus::Added);
        assert_eq!((entry.added, entry.removed), (0, 0));
    }

    #[tokio::test]
    async fn two_hunks_keep_their_own_line_numbers() {
        // Far enough apart that ten lines of context on each side of the
        // two changes still leave a gap between the hunks.
        let before = (1..=60).map(|i| format!("line {i}\n")).collect::<String>();
        let after = before
            .replace("line 3\n", "LINE 3\n")
            .replace("line 50\n", "LINE 50\n");
        let repo = two_commits(&[("a.txt", &before)], &[("a.txt", &after)]).await;
        let diff = head_diff(&repo, "a.txt").await;

        assert_eq!(diff.hunks.len(), 2, "far apart changes make two hunks");
        assert!(diff.hunks[0].old_start <= 3);
        assert!(
            diff.hunks[1].old_start > diff.hunks[0].old_start + diff.hunks[0].old_lines,
            "the second hunk starts after the first one ends"
        );

        let second = diff.hunks[1]
            .rows
            .iter()
            .find(|r| r.kind == RowKind::Add)
            .unwrap();
        assert_eq!(second.text, "LINE 50");
        assert_eq!(second.new_line, Some(50));
    }

    #[tokio::test]
    async fn a_root_commit_diffs_against_the_empty_tree() {
        let repo = build_repo(&[commit("first").file("a.txt", "one\ntwo\n")]).await;
        let git = Git::discover(repo.path()).await.unwrap();
        let entries = files(&git, EMPTY_TREE, "HEAD", &How::default())
            .await
            .unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, FileStatus::Added);
        assert_eq!(entries[0].added, 2);
    }

    #[tokio::test]
    async fn a_path_with_a_space_survives_the_round_trip() {
        let repo = two_commits(&[("a.txt", "a\n")], &[("dir/a file.txt", "one\n")]).await;
        let (_, entries) = head_files(&repo).await;

        assert!(
            entries.iter().any(|e| e.path == "dir/a file.txt"),
            "{entries:?}"
        );
        let diff = head_diff(&repo, "dir/a file.txt").await;
        assert_eq!(diff.hunks[0].rows[0].text, "one");
    }

    #[tokio::test]
    async fn a_file_the_change_does_not_touch_is_none() {
        let repo = two_commits(&[("a.txt", "a\n")], &[("a.txt", "b\n")]).await;
        let git = Git::discover(repo.path()).await.unwrap();

        let missing = file(&git, "HEAD^", "HEAD", "other.txt", None, &How::default())
            .await
            .unwrap();
        assert!(missing.is_none());
    }
}
