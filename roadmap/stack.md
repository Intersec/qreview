# Stack and decisions

This document records the technology choices and the reason for each one. A
decision that changes gets a new entry with a date. Nothing is deleted.

## 2026-08-20 — TypeScript on both sides — SUPERSEDED

> **Superseded the same day** by *A Rust binary with a Vue interface*, below.
> The single binary turned out to be a requirement, not a later comfort, and
> the argument below has a hole: it assumes the colors are computed in the
> browser.

**Decision.** One language for the whole tool. A Node command line and server,
a Vue 3 single page application, one test runner.

| Layer | Choice |
|---|---|
| Command line | Node 24, TypeScript, `commander` for the arguments |
| Server | Fastify on `127.0.0.1`, a random port |
| Git access | The `git` binary, run as a child process |
| Interface | Vue 3, TypeScript, Vite, Tailwind CSS, Pinia |
| Colors | Shiki, the TextMate grammars that VS Code uses |
| Tests | Vitest |
| Style | ESLint and Prettier |

**Why.** The color requirement decides it. Gerrit-quality colors with a map
from extension to language means TextMate grammars, and the good
implementation of those grammars is Shiki, which is JavaScript. A Rust or a
Python server still needs the JavaScript interface for Shiki. A second
language then buys nothing and costs a build.

The second reason is a sibling project on the same stack. Its conventions,
its CI file, and its test layout transfer to this repository.

**Rejected: a Rust server with a TypeScript interface.** One static binary is
the real advantage, and it is a distribution problem, not an architecture
problem. Node has a single executable application mode, and `bun build
--compile` makes one binary. We can add that later without a rewrite.

**Rejected: a Python server with a TypeScript interface.** Two languages
anyway, slower on a large diff, and the hardest of the three to hand to a
colleague.

**Why the `git` binary and not a library.** `libgit2` bindings and `isomorphic-git`
both drift from the behavior of the installed `git`. The tool must agree with
what the developer sees in the terminal, including the local
`diff.algorithm` and `diff.renames` configuration. A child process is also
easier to test, because the fixture is a real repository.

## 2026-08-20 — A Rust binary with a Vue interface

**Decision.** The server, the git access, the diff, the colors, and the
storage are Rust, built into one binary. The interface stays Vue 3 with Vite,
and the built assets are embedded in that binary.

| Layer | Choice |
|---|---|
| Command line | Rust, `clap` |
| Server | `axum` on `tokio`, bound to `127.0.0.1` |
| Git access | The `git` binary, run as a child process |
| Diff | Our parser of `git diff-tree -p`, `similar` for the word diff |
| Colors | `syntect`, TextMate grammars, CSS classes as output |
| Assets | `rust-embed`, the Vite output inside the binary |
| Interface | Vue 3, TypeScript, Vite, Tailwind CSS, Pinia |
| Tests | `cargo test`, `insta` for snapshots, Vitest for the interface |
| Style | `rustfmt`, `clippy`, ESLint, Prettier |

**Why the earlier argument fails.** It said that Gerrit-quality colors need
TextMate grammars, that the good implementation of those grammars is Shiki,
and that Shiki is JavaScript. The first two hold. The third only matters when
the browser does the highlighting. `syntect` reads the same grammars in Rust.

**What the move gains, beyond the binary.**

- The server sends rows that already carry their syntax spans and their
  intra-line diff spans, composed once, in one place that a snapshot test
  pins. Today those two are merged in the browser, per file, on every open.
- No grammar is downloaded. A 5000 line file costs the browser nothing but
  the text.
- `syntect` emits CSS class names, so a theme is a stylesheet. Light and dark
  need no second pass of highlighting.
- A grammar is data. A user drops a `.sublime-syntax` file in the
  configuration directory and gets a language, with no rebuild. A house file
  format therefore needs no change to this repository.

**What it costs.** Two languages and two toolchains, which the earlier entry
called a cost that bought nothing. It now buys the binary. Node becomes a
**build-time** dependency only: nobody who runs qreview needs it.

**Rejected: a Rust interface with Leptos or Dioxus.** One language everywhere
and no Node in the build. Rejected because the interface is the hard part of
this tool, a WASM bundle is not smaller than the Vite output, and the Vue
ecosystem is what this organization knows.

**Rejected: no build step for the interface, plain ES modules.** It removes
Node from the build, and it removes Tailwind, single-file components, and the
type checker with it. The interface carries comment threads, a patch set
selector, virtual scrolling, and keyboard navigation. That is not hand-rolled.

## 2026-08-20 — Make drives the build, xtask does the chores

**Decision.** `make` is the entry point. It calls `npm` for the interface and
`cargo` for everything else. Release chores live in a `cargo xtask` crate.

```
make build     npm ci + vite build, then cargo build --release
make dev       the Rust server, and Vite with a proxy on /api
make check     the whole gate, the only command before a commit
make install   the binary into ~/.local/bin
```

**Why `make` and not a build script.** A `build.rs` that runs `npm` couples
every `cargo check` to the interface build, and a build script that reaches
the network is bad practice. `make` keeps the two builds separate and lets
either one run alone.

**Why an xtask crate and not a shell script.** The release collects the
changelog fragments, writes `CHANGELOG.md`, bumps the version, and tags. That
is parsing and rewriting files, which is fragile in shell. `cargo xtask`
compiles, and it adds no tool to install.

**The version lives in `Cargo.toml`**, alone. The `package.json` of the
interface is private and carries no version.

**The release artifact is a `x86_64-unknown-linux-musl` binary.** A glibc
binary built on one distribution fails on an older one, and that is the first
thing a colleague hits. musl links statically and removes the question.

Measured on the scaffold: 1.9 MB against 1.8 MB for the glibc build, and
`ldd` says `statically linked`. It costs no C toolchain, because Rust links
musl with its own bundled linker. `make dist` adds the target when it is
missing, so the only prerequisite is rustup, which asdf already uses to
install Rust.

Measured again at v0.1.0, with the interface and 199 grammars inside it:
**6.2 MB**, still statically linked, and it serves a review with `web/dist`
deleted. The grammar set is most of the growth, and it is what makes a `.blk`
file read as C with no configuration.

## 2026-08-20 — Comments live in the state directory of the user

**Decision.** Comments are stored under `~/.local/state/qreview/`, keyed by
repository identity and then by `Change-Id`.

**Why.** The data survives a `git clean`, a worktree removal, and a reclone.
It never enters the working tree, so it can never be committed by accident.
The `XDG_STATE_HOME` variable is honored when it is set.

**Cost, accepted.** The comments do not travel with the checkout. A second
worktree of the same repository shares the comments, which is what we want,
because the change is the same change.

**Rejected: `git notes`.** Notes are shareable. They also conflict on a
rebase, need explicit refspecs to fetch and push, and are hard to repair by
hand. Sharing is not a goal at any version: a review that a colleague must see
belongs on Gerrit.

**Rejected: `.git/qreview/`.** Simple and close to the repository, but it dies
with the clone, and a review of a series is exactly the work you do not want
to lose.

## 2026-08-20 — Gerrit patch sets are in v1

**Decision.** The ssh query to Gerrit ships in the first version, not later.

**Why.** The patch set axis is the reason the tool exists. A version without
it is one more GitHub-style diff viewer. The local `--prev` option covers only
the commits that are still in the reflog of the developer.

**Cost, accepted.** The network appears in v1. It is contained: one module,
one command, one parser, and a hard rule that no test touches the network.

## 2026-08-20 — Apache-2.0, open source

**Decision.** Apache-2.0. The project is open source. No document names a
host, a repository, a branch, or a service that belongs to one organization.
Examples use `review.example.com` and `myproject`.

**Why.** A permissive license with a patent grant, and the one a sibling
project already uses.

**This entry replaced an earlier one** that planned an internal repository
first and a publication later. That plan is void, so the entry is rewritten
and not superseded: it holds no reasoning worth keeping. The rule it produced
survives and is stronger. A site specific language map belongs in the
`.qreview.json` of that site, not in this repository.

## 2026-08-20 — One `main` branch, tags, changelog fragments

**Decision.** One long-lived branch. Short feature branches. Semantic version
tags. One file per changelog entry under `changelog/`.

**Why.** The tool is small and has one developer. The fragment system exists
because a shared `Unreleased` section conflicts on every rebase.

## 2026-08-20 — The series is a walk, not a resolution

**Decision.** The series loads in batches from the head, backwards, following
the first parent. It stops at a boundary that names its reason. Every stop
carries a **Load 5 older** action.

**Why.** The start of a series is often impossible to compute. A base that is
wrong by one commit used to mean a restart with `--base`. Now it means one
click. The refusal on a series of more than 50 commits is removed, because
nothing loads 400 commits any more.

**The guess.** When no base resolves, the tool guesses, and it says that it
guessed. The cap is 10 commits. The signals are, in order: a merge, a tag, a
commit on a remote-tracking ref, an author who is not the user, then the cap.

**Assumption to correct if it is wrong.** The last two signals end the guess
only. They are not boundaries in a later batch. A pushed commit can still be
under review, and a colleague's commit can sit inside a series, so both make a
bad hard stop but a good hint for the first screen.

## 2026-08-20 — A merge is reviewed against the auto-merge

**Decision.** The walk stops at a merge and never crosses one in silence. A
merge is reviewable, with the Gerrit model: the default base is the auto-merge
tree, and parent 1 and parent 2 are selectable. A merge list tab names the
commits it brings in.

**Why, measured.** On a real merge between two release branches of a large C
code base, the diff against the auto-merge is 8 406 lines and the diff against
the first parent is 140 774. The large number is work already reviewed on the
other branch. The small number is the conflict resolution, which was reviewed
nowhere. Such a merge often carries hand-resolved conflicts, so those lines are
real risk.

**How.** `git merge-tree --write-tree <p1> <p2>` prints the tree on its first
line. Then `git diff-tree -p <tree> <merge>`. It needs git 2.38 or later,
tested on 2.43. Older git falls back to `git diff-tree --cc`.

## 2026-08-20 — What the grammar set carries, measured

The set is `two-face`, the grammars `bat` ships, read by `syntect` with the
pure-Rust regex engine. It holds 199 syntaxes. Measured, for the languages the
built-in map names:

| Language | Bundled |
|---|---|
| C | yes |
| Python | yes |
| D | yes |
| Jinja2 | yes |
| **Cython** | **no** |

So `.iop` maps to D, which was the plan, and `.pyx`, `.pxd` and `.pxi` map to
Python. Cython is Python with types, so the loss is small: the types read as
identifiers. A user who wants better drops a `.sublime-syntax` file in the
configuration directory, and no rebuild is needed.

> **`.iop` superseded on 2026-10-22** by *IOP gets a grammar of its own*,
> below.

A test holds this. Every language the map names must resolve to a grammar,
because a map entry that resolves to nothing shows the file as plain text
while looking configured.

## Open questions

(The Cython question is answered below, under *What the grammar set carries*.)
- **Other platforms.** The tool is built and tested on Linux, and that is the
  only target. Nothing in the design stops the others, and nothing has tried
  them.
- **Big files.** The limit at which the interface becomes slow is unknown.
  Task M3 measures it on a real commit of 100 files or more.

## 2026-08-22 — The commit message is a file, without the Gerrit header

Gerrit shows the commit message as a file named `/COMMIT_MSG`, with a header
of five lines above the message: the parent, the author, the author date, the
committer and the committer date. This tool keeps the name and drops the
header.

Two reasons. The change bar already names the author and the commit, so the
header repeats what the reader sees. And the committer date changes at every
amend, so a diff of one patch set against the next would always carry a
change in the message, whatever the author wrote.

The diff of two messages comes from the `similar` crate, not from `git`. Two
messages are not blobs. Diffing them with `git` needs them written somewhere,
and the tool writes nothing. `similar` is already a dependency, for the
intra-line spans.

## 2026-08-27 — A comment on the left side, and what the export calls it

GitHub issue #4 asks for a remark on a line the change deletes. Every line of
the left column takes one, deleted or not: the column is the side, and a
reader who wants to speak of the version before the change should not have to
find a deleted line first. The store already held the side of an anchor, so
nothing in the storage format moves. Two things did.

`anchor.rs` short-circuited the old side: it kept the line the comment was
written on, never moved and never lost. That reads the same number on every
patch set, and a rebase that moves the line moves the comment under it in
silence. The three branches of `design.md` section 5.3 now run against the
tree the side names, so the old side is anchored on the base.

The export names a place as `` `path:line` ``, and a line that only exists
before the change reads as a line of the new file. An old side place now
reads `` `src/net.blk:42` (before the change) ``. The suffix is added, so
every export written until now says the same thing it said.

## 2026-08-27 — The work that is not committed, as a change of the series

GitHub issue #6 asks to review the tracked changes that are not committed.
Two rules of the project stand in the way, and only one of them moves.

**Nothing reads the working tree** stays. `git stash create` hashes the
tracked changes into the object database and returns a commit for them,
without touching the index, the working tree or a ref. Everything after that
reads the object database the way it reads any other commit: the diff, the
blobs, the highlighting, the anchoring. No code path opens a file of the
tree.

**The only write is `git fetch`** moves, a little. The tool now writes objects
of its own: the blobs and the tree of the uncommitted work, and one commit to
hold them. It still writes no ref and no file of the working tree, so nothing
a person can see changes, and git prunes what nothing points at. The rule was
about not touching the reader's checkout, and it still holds.

The stash commit is a merge of `HEAD` and the index, and a merge is a boundary
everywhere else in the tool. Only its tree is used: `commit-tree` makes a plain
commit of that tree on `HEAD`. The dates are fixed to the epoch, so the same
working tree always gives the same commit, and a reload does not move the sha
on the screen nor write a second object for the same work.

The change is keyed `working-tree`, not by a sha: the commit changes at every
keystroke, and a remark on the work has to outlive that. It is shown only when
the series stands on the checkout, because a series read from another revision
has nothing to do with what sits in the tree. `--no-worktree` and
`series.worktree` turn it off.

## 2026-08-27 — The export quotes a cut inside a line, not its columns

A comment can open or close inside a line, and the store keeps the two
offsets in UTF-16 units. The export printed the lines alone, so a remark on
`for (;;)` read as a remark on the whole line, and one on the last sentence
of a paragraph read as one on its last two lines (#8).

The heading now quotes the text the bounds cover: `` on `for (;;)` `` on one
line, `` from `…` to `…` `` over several. Two other shapes were weighed.
Columns, `42:9-17`, ask the reader to count in units it does not know, and
the count changes with the encoding. A caret line under the code, the way a
compiler points, breaks on a tab or a wide character, because the caret line
has neither. A quote is right whatever the line holds, and the reader can act
on it as it stands.

Bounds that fall on the ends of the lines quote nothing. A mouse selection of
whole lines arrives as `0` to the length of the last line, and quoting two
full lines there would repeat the excerpt.

A quote alone is not enough when the text occurs more than once on its line:
`` on `%d` `` names both `%d` of a format string. The heading then counts,
`` on the second `%d` ``, in words rather than columns for the reason above.
The count is over the occurrences of the quoted text on that line, the
spaces around the selection left out.

## 2026-08-27 — The export marks the lines a comment covers

An excerpt showed the commented line with two lines of context above and
below, all with the same weight, and the number in the heading was the only
thing that said which line the remark was about. A Claude session reading a
comment on line 37 of a commit message applied it to line 38, whose text the
remark fitted better, and rewrote the wrong bullet (#12).

The lines a comment covers now carry a `>` at the left edge of the excerpt,
the way pytest marks the failing line, and the opening of the export says
once what the marker means. A reader that is told the convention does not
have to infer it.

Three other answers were weighed. Less context would make the excerpt
harder to find once the line numbers have drifted. An underline under the
text breaks on a tab or a wide character. The `grep` convention, `:` after
the number of a match and `-` after a context line, is a marker that a
reader has to know to see.

## 2026-08-31 — The name of the repository crosses the wire

GitHub issue #17 asks for the repository and the commit title in the page
title. The subject was already on the wire; the name of the repository was
not. `Series.repo` carried the root path, the canonical remote URL, and the
store identity, and none of those is what a person calls the project.

`RepoInfo` gains `name`. `repo::info` computes it once, out of the last part
of the remote path, or out of the directory of the checkout when there is no
remote. That is the definition `Session::project()` held for the export, so
the export and the page title now say the same word.

The title reads `<repository> · <subject>`, and falls back to `qreview` until
the series lands. The repository comes first because it does not change while
the window is open, so a row of tabs sorts by review rather than by change.

## 2026-08-31 — A refresh that resolves the series again

GitHub issue #16 asks for a button that reads the current state of the
repository. `GET /api/session` already caught up with the working tree at
every page load, and nothing else: a commit amended or added left the series
stale, and only a restart of the tool fixed it.

`POST /api/session/refresh` resolves the head and the base again, out of the
`Options` the run started with. The session keeps those options now, and the
size of every batch the reader loaded, so a series read down past a merge
comes back as deep as it was. A page load stays cheap: it must not walk the
history a second time, and only the reader asking outright does.

Three things are read again with the series: the Gerrit coordinates, because
the head can be another commit and the branch is read from it; the answer
kept for each Gerrit change, because a patch set pushed since the page loaded
is part of what the repository holds now; and the comment counts.

Nothing is deleted. A change the walk no longer meets leaves the series, and
its remarks stay in the store, so a rebase away and back finds them again.

## 2026-09-07 — The merge is a change of the series

`Review the merge` was a button on the boundary card. The walk stopped at a
merge and left it out of the list, so the card was the only way in. Two
things were wrong with that.

The button was easy to miss, and it was not needed: `Load 5 older` already
put the merge in the list, and the reader who clicked it got the merge as an
ordinary change. So the tool had two doors to one room, and the file list was
drawn behind one of them only.

The walk now loads the merge and stops under it. On a merge boundary,
`Boundary.commit` is the first parent of the merge rather than the merge
itself, and the card below the merge reads `under the merge <sha>` with both
parents on it. Nothing crosses the merge on its own: the commits it brings in
are still another line of history, and `Load 5 older` follows the first
parent.

What this costs: a comment written on a merge through the old button was
filed under the bare hash of the commit, because that is the key the card
passed. A merge is keyed like every other change now, by its `Change-Id` or
by `sha-<hash>`, so a file named after the bare hash is not read any more.
Nothing migrates it. The file stays where it is, and a rename to the key of
the change brings those remarks back.

## 2026-09-07 — The bases of a merge live in the base selector

Gerrit puts the auto-merge and each parent in the same dropdown as the patch
sets, because all of them answer one question: what is this version read
against. qreview had them on a strip of buttons of their own, and the strip
appeared for the merge under the boundary alone. A merge opened from the list
offered no parent at all.

The base selector now offers the auto-merge, `parent 1` and `parent 2` when
the change is a merge, above the patch sets. The auto-merge is the default,
so it is the option the selector opens on, and it is the same value the
server already answers to. `ChangeSummary` gains `parents`, the hashes of the
parents of the commit, so the selector can name each one.

The strip stays for what a dropdown cannot say: the note that explains what
the auto-merge shows, and `What it brings in`.

## 2026-09-07 — The place of the reader is in the URL

The interface had one address for the whole review. The back and the forward
arrow of the browser did nothing, and a reload came back to the newest change
whatever the reader had open. Reading a series of eight changes means walking
away from a file and back to it, and the tool had no way back.

The place is now in the fragment: `#change=<key>&file=<path>&ps=<n>&base=<b>`.
`place.ts` maps it both ways, and `Session` needs no route: the browser holds
the history, the server answers the same one address, and the token stays in
the query where it was.

Two rules make the entries match what the reader did.

A move writes twice. The place the reader is going to is pushed when they
click, so Back answers at once and does not wait for a diff to arrive; the
place the move landed on then replaces that same entry. Opening a change
lands on a file of it, and a reader who counts their clicks counts one.

Only the newest move writes what it landed on. Picking a file while the
change is still loading is two moves that overlap, and the older one must not
put its place over the newer one. The store already works that way for the
pane, and the URL now agrees with it.

A fragment that names a change the series does not hold opens the newest
change instead, which is where a run with no fragment starts. An old link and
a commit deeper than this batch are the same case, and neither is an error.

## 2026-09-11 — The guess bounds itself the way Gerrit bounds a push

The guess ended a series at the first commit that a remote-tracking ref
reached, or that somebody else wrote. Both rules were wrong often enough to
make the tool unusable on two ordinary cases.

A branch pushed for review is itself a remote-tracking ref, and that ref
reaches every commit of the series. So on a pushed branch the guess stopped
under the head, and every click after it loaded one commit. A reader walked
the history one commit at a time.

A series written by somebody else stopped at its first commit, because the
rule compared each author against `user.email`. Reviewing another person's
work is the point of a review tool.

**What Gerrit does.** `GetRelatedChangesUtil` answers with the changes that
share a *group*. `GroupCollector` assigns the groups on a walk *between the
branch tip and the tip of the push*: a commit whose parents are all merged
into the branch opens a new group, and any other commit takes the group of
its parent. `ReceiveCommits.markHeadsAsUninteresting` sets that bound to
every ref under `refs/heads/`, plus the target branch.

So a Gerrit series is every commit that the pushed tip reaches and that no
branch head reaches. No tag ends it. No author ends it. There is no cap, and
a merge is walked through rather than stopped under.

**Decision, three parts.**

A remote-tracking ref that reaches the head of the series is ignored. It
reaches the whole series, so it says where nothing starts. Gerrit bounds a
push with the branch heads and never with the ref being pushed, and this is
the same rule. A ref that does not reach the head still ends the guess.

The author signal compares against the author of the **head of the series**,
not `user.email`. A series belongs to whoever wrote its newest commit.

Both signals end the **first batch only**. `design.md` said so from the
first day, and the code tested `plan.guessing`, which says that no base
resolved, not that this is the first batch. Every later batch applied them
again.

**Kept: the tag.** Gerrit does not stop at a tag, and this tool does. A
release is a boundary a reader wants to see, the card names it, and one
click crosses it. The cost is a short batch, and the card now says which
commit comes next, so the reader sees what a click would bring.

## 2026-09-11 — Gerrit names the branch, and a base is never thrown away

Two faults met on one repository and made the series wrong in two ways.

**The query filtered on a branch a clone cannot read.** Every Gerrit query
carried `branch:<b>`, and `b` came from the `.gerrit-branch` file of the
reviewed commit. That file names the *integration* branch. Work pushed to a
feature branch under it carries the same file, so the filter named the wrong
branch and the server matched nothing. The answer reads as `Ok(None)`, which
is the normal answer for a change that was never pushed, so nothing was
printed: a change that is on the server showed no patch set, no posted
remark and no link.

**Decision.** A query asks by `Change-Id` and project alone. Those two find
the change. A cherry-pick can put the same `Change-Id` on two branches, and
`gerrit::pick` sorts that out: the change that holds the commit under review
wins, then one that is still open, then the first. The branch a person reads
comes from the answer, the only place that knows it.

**The base was computed from that same wrong branch.** Rule 5 read
`.gerrit-branch` and found the integration branch, 120 commits below the
head, where the real branch sat 75 below.

**Decision.** A rule under the local ones: the merge base with the branch
Gerrit says the change is on. It is asked only when the local rules answered
nothing, or answered further than `series.maxCommits`. A base that near is
trusted as it is, so a repository whose local rules work pays no round trip,
and a server that says nothing leaves the local base standing.

**A correct base was then thrown away for its length.** `series.maxCommits`
was a rejection: a base further than 50 commits was called wrong and the
guess took over. So the 75-commit base was dropped for a 10-commit guess,
which knows less about the same repository.

**Decision.** A base is never thrown away, and `series.maxCommits` stops
being a rejection. It is where the series ends. The
first batch loads at most `series.maxCommits` of it and stops on a `batch`
boundary that says how far the base still is. The card carries `remaining`
and a second button, **Load the rest (N)**: the end is a number there, not a
walk. The number is on the button because a base that is wrong is a base
that is far, and the reader sees that before clicking.

## 2026-09-23 — A Gerrit remark shows on its own version only

A remark posted on patch set 1 followed its line into the version being
read, and only into its right column. Two faults came of that. Read against
patch set 1, the remark stood at the top of the file with "no line here",
while its line was in the left column. Read on patch set 2, the remark of
patch set 1 showed too, and it spoke of code that was not on the screen.

**Decision.** A Gerrit remark shows on the version it was posted on and
nowhere else, the way Gerrit shows it, and the rule of section 5.4 for the
remarks of the session. `/posted` takes `base`, keeps the remarks of the
version on the right and of the patch set on the left, and places each on
its own version. `Placed` carries a `side`, so the interface puts each one
in its column. A remark of any other version is not in the diff; opening its
patch set, on either side, shows it.

## 2026-10-03 — The review is a conversation with an agent

The only way from the review to an agent was the export: the reader copied
it, pasted it into a session, and read the answers in the terminal. The
answers were not on the lines, the agent could not write into the review,
and a question of the agent had nowhere to wait for the reader. Section 5.2
said a comment stands alone, with no author, no reply and no resolving,
because a review of one's own series has no second party. An agent is that
second party.

**Decision.** A remark opens a thread. Each comment carries an `author`,
`reader` or `agent`. A reply names its remark in `parent`. The remark that
opens a thread carries `done`, a Done box as in Gerrit, and a reply of the
agent can be `blocked`, a question the reader must answer first. The store
goes to format 4; every new field has a default, so a file of format 3 reads
as remarks of the reader, each alone. Done threads are counted nowhere and
left out of the export.

The agent stays in its own terminal, and qreview never starts it. It writes
through commands of the binary (`comment`, `reply`, `wait`, `refresh`,
`export --json`), which find the running server in `server.json`, a file
with the port and the token that only the user can read. The server stays
the only writer of the store, and numbers its writes on `/api/events`, so
the interface sees a reply of the agent, and the agent sees a remark of the
reader, without a reload.

Rejected: qreview starting `claude` itself. The tool would then write the
working tree through the agent, depend on one vendor, and send the code to
a network service. Rejected too: the commands writing the store files
directly. Two writers on one file need a lock, and the interface would have
to watch the files to see a reply.

Issue #23.

## 2026-10-03 — A Unix socket for an agent in a sandbox

Claude Code can run each command of an agent in a sandbox with a network of
its own. There, `127.0.0.1` is the loopback of the sandbox, not of the
machine, and the proxy of the sandbox refuses the loopback too. The
commands of the agent could not reach the server, and an organisation can
forbid the setting that takes a command out of the sandbox.

**Decision.** The server also listens on `/tmp/qreview-<uid>/<repo-id>.sock`,
and `server.json` names it. The commands try it before the port. A sandbox
shares `/tmp` with the machine, so the socket is in reach where the port is
not. The directory has mode `0700` and is refused when another user owns
it or others can enter it; the socket has mode `0600`; the token is asked
for as on the port. A Unix socket is no network interface: the rule that
the server binds `127.0.0.1` only still holds for the network.

`/tmp` itself and not `$TMPDIR`: a sandbox points `$TMPDIR` elsewhere, and
the server and the agent must name the same file.

Rejected: letting the loopback through the proxy of the sandbox. It opens
every service of the machine to every sandboxed command, where the socket
opens qreview alone.

Issue #23.

## 2026-10-03 — A new version is declared, and its threads follow it

After an amend, the remarks of the old version stayed on it, marked
previous, and the new version read as if nobody had reviewed it. An agent
that corrects a change and amends it then answered on a version the reader
no longer looks at. Finding the old version also leaned on the
`Change-Id`, or on a guess from the reflog without one, and many
repositories carry no `Change-Id`.

**Decision.** The agent declares the new version: `qreview migrate --from
<old> --to <new>`. The link is stored per commit, `previousVersion` and
`nextVersion` in `commits/<sha>.json`, so it needs no `Change-Id`; one that
is present is only checked. The threads of the old version move to the new
one with a line map from `git diff`, and each remark keeps its earlier
places in `moves`. The move is declared and recorded, so section 5.4's rule
against silent moves holds. The reflog guess stays for an amend that nobody
declared.

The remark takes the new `commit` and anchor, and the old ones go to the
history, rather than the other way round: every reader of the store already
reads `commit` and `anchor`, and keeps working unchanged.

Fix asks the agent for the work from the browser, behind a dialog on `a`,
so a key typed by mistake sends nothing. Clean deletes the done threads of
a change, after an Undo of three seconds.

Rejected: keying the review by a declared change id of qreview's own. It
would be a second identity beside the `Change-Id`, invisible in git, and
lost with the state directory.

Issue #24.

## 2026-10-05 — The agent answers one thread, when asked

In a field test, `qreview wait` woke the agent on every write of the
reader. The agent answered remarks the reader was still writing, spent a
turn on each change, and lost itself when the reader deleted a remark it
was answering.

**Decision.** `qreview wait` returns on a request alone. The reader asks
about one thread: **Ask agent** on the thread, or **Save and ask** in a
box. Ctrl+Shift+Enter does both, in a box and on the line of a thread.
The request is an `ask` event that names the thread, and `wait` hands it
over with the remark and its replies. Every other write still reaches the
page at once, and wakes nobody.

One thread per request, because the reader asks a question where it
stands, the way a reviewer replies in Gerrit. A request for the whole
series would answer threads that were not finished.

Issue #23.

## 2026-10-12 — A page catches up once a fix is over

During a fix, the page reloaded at every reply and every migrate of the
agent, and read the whole series again for each commit a rebase rewrote.
It flickered for minutes, and a reload could close a box the reader was
typing in.

**Decision.** The end of a fix is the next `qreview wait` of the agent: it
goes back to waiting once its work is done, so that costs it no command.
The server writes an `idle` event then, and says `working` on every answer
of `/api/events` until it does. The page holds the writes of the agent
while it works, says so, and reads once at the end, or once every ten
minutes of a long fix. While a fix runs the agent counts as present, for 30
minutes at most, where it was taken for gone two minutes after its last
wait.

The drafts follow the new version: the `migrated` event names both
versions, and `POST /api/map` gives the page the new place of each draft by
the line map of the threads. Replies and edits keep a draft too, under
their thread.

Rejected: a reload after some seconds of quiet. The agent goes quiet while
it thinks, so a fix still reloaded several times. Rejected too: a command
that says the fix is over. One more rule for the agent to forget, where
the wait comes on its own.

Issue #24.

## 2026-10-13 — A moved thread stays readable on its old version

A migrate moved a thread to the new version and kept its old place in
`moves`, but nothing read `moves`: on the old patch set, the thread was
gone. The record of a round must stay readable where it was written.

**Decision.** The comments route rebuilds, for the versions on the screen,
a read-only copy of each thread that left them: at its old place, with the
replies written on that version, tagged with where it went. The copies are
built on each read and never stored, so the format does not change, and
the thread stays one thread for the counts and the export.

Rejected: copying the thread at the migrate, one copy per version. Two
stored threads would drift apart, and the counts would need to tell them
apart.

Issue #24.

## 2026-10-16 — The binary carries the procedure of the skill

The skill was a file to copy into `~/.claude/skills`, and nothing tied it
to a binary. A team that installs qreview for everybody installs one
release. A skill copied from another checkout names commands that this
release does not have, or misses the ones it has.

**Decision.** The procedure lives in the binary, and `qreview skill`
prints it. `skills/qreview/SKILL.md` keeps its description, which tells the
agent when to load the skill. Its body only says to run `qreview skill`.
The skill and the binary are then the same release by construction,
whatever installed the binary. A test fails when the procedure names a
command that the binary does not have.

The file of the skill changes only when the way to read the procedure
changes. A plugin marketplace can serve it from this repository with a
version of its own, and a release of qreview needs no change there.

Rejected: a plugin that downloads the binary of its release. It puts a
second qreview beside the one that a team installs, and a server started
with one answers the commands of the other. Rejected too: the skill beside
the binary, in the directory that a team installs. Each reader then links
it into their agent by hand.

## 2026-10-21 — One server per worktree

The address of a server was `server.json` in the store of the repository,
and the store is shared by the worktrees of a clone. A second worktree then
found the server of the first one: `qreview` said that a server already ran
and stopped. Two worktrees could not be reviewed at the same time.

**Decision.** The store stays one per repository, so a remark follows its
commit from one worktree to another. The address file and the socket carry
an id of the worktree: `server-<worktree-id>.json` and
`<repo-id>-<worktree-id>.sock`. The id is a hash of the real path of the
worktree. Two servers can now write one store, so each read of a change
file and the write that follows it hold a file lock on the store.

Rejected: one store per worktree. The remarks would not follow a commit
from one worktree to another, and the store of a second worktree would look
empty after the upgrade.

## 2026-10-21 — The page, the server and the agent say when one is gone

When the server stopped, the page stayed and every click failed. When the
page closed, the terminal said nothing. When the agent stopped waiting, the
page only greyed out Fix, and the reader did not know why. A `qreview wait`
failed as soon as its server stopped.

**Decision.** Each party learns of the others through the wait on
`/api/events`, which both already hold:

- The page sends `who=reader`. The server prints in its terminal when a
  page first waits, when no page has waited for 3 seconds, and when a page
  waits again. A reload opens a new wait within a second, so 3 seconds
  keep a reload from counting as a close.
- The page takes a request that reaches nothing, or a refused token, for a
  stopped server. It closes its tab when the browser lets it, and shows a
  banner when the browser refuses.
- The answer carries `left`: an agent listened, and listens no more. The
  page asks the reader to start the agent again. An unanswered `ask` keeps
  the agent present for ten minutes, so a long answer is not a false
  `left`.
- `qreview wait` looks for a server every second until its time runs out,
  so the agent attaches again to a server that the user restarts.

Rejected: a server that stops when the page closes. The agent can still
work, and a reload would kill the review.

## 2026-10-22 — An agent that stops its wait is gone in 5 seconds

The page and the terminal said "agent connected" for two minutes after the
agent stopped its `qreview wait`. The two minutes covered the time
between two waits, and the server did not tell that time from a stopped
wait.

**Decision.** The server tells them apart by how the wait ended. A wait
that answered keeps the agent present for 30 seconds: the agent reads the
answer and starts the next wait. An `ask` and a fix keep it present longer,
as before. A wait that the agent hung up on keeps it present for 5 seconds,
enough for a wait that it starts again at once. The hang-up wakes the
waits of the pages, and they answer when the 5 seconds run out.

Rejected: a ping from `qreview wait` while it blocks. The server already
learns of a hang-up at once, because the connection closes. A ping adds
nothing to that, and the time between two waits stays.

## 2026-10-22 — IOP gets a grammar of its own

`.iop` mapped to D, the closest grammar of the `two-face` set. On 233 IOP
files, D marks 3 833 characters of valid code as invalid, which the page
paints white on red. They sit on `typedef`, `class` and `package` lines, on
attributes, on the `out` of an RPC, and on the `};` that closes a type.

**Decision.** The binary carries `crates/qreview/grammars/iop.sublime-syntax`.
IOP was already a built-in language: the map has carried `iop → d` since
2026-08-20. So this changes how qreview colors IOP, not whether it knows it.
The language map loses its `iop` entry, because the grammar claims the
extension. If `.qreview.json` or the user configuration maps `iop` to `d`,
the file keeps D, because an entry of the user wins. The export takes the
language of a fence from the map, so a remark on an `.iop` file now gets a
bare fence, like a remark on a `.c` file.

**Why a set of its own.** If one grammar joins the `two-face` set, all 199
grammars of that set are linked again. Measured, that costs 750 ms at every
start in release, and 4.9 s in each debug test that builds a highlighter.
The `two-face` set alone loads in 3 ms. The IOP grammar alone links in 9 ms,
on the first file that the `two-face` set does not claim. So the highlighter
holds two sets and asks `two-face` first. The grammars of the configuration
directory join the `two-face` set, so a grammar of the user wins over ours.

Rejected: a dump of the joined set, written by the build script. It adds
`syntect` and `two-face` to the build dependencies, and the build script runs
again at every commit, because it watches `HEAD`.

## 2026-10-26 — A Markdown file can be read rendered, beside its diff

A Markdown file reads poorly as a diff. A paragraph is one long line, and a
table is a grid of pipes. The page already rendered the body of a comment,
with `marked`, but not a file.

**Decision.** A Show rendered button on a Markdown file opens the rendered
page in a pane beside the diff, the way Gerrit shows one. The server renders
the new side with `pulldown-cmark`. Each block carries its lines in the
source, and the pane follows the diff by them as it scrolls. The pane is
read only. A bar in its margin marks the blocks that the change touches,
and a tick marks where lines went away, so a long file with several
changes shows where to look. See design section 3.8.

The reader asks for it. A file always opens on its diff alone, so a review
that never renders a file costs what it did before.

Decided on 2026-11-04: while the pane is open, the diff wraps its long
lines, whatever `diff.wrap` says. Beside the pane, the diff has about half
the width. Without the wrap, a table as wide as its longest line put the
buttons of a gap under the pane, out of reach. The setting does not change:
a diff with no pane beside it still follows it.

**Why on the server.** The rows leave the server finished, and this HTML
does too. The server also holds `syntect` for the code blocks.
`pulldown-cmark` gives the byte range of each block, which is what the pane
follows the diff by. A `marked` token carries no line number.

**Rejected: the rendered page in place of the diff, with the changed blocks
painted and remarks written on its blocks.** It was built first. Read in
use, the reader wants the diff and the page side by side, and does not
expect the diff inside the page. The diff already says what changed, and it
already takes remarks. A bar in the margin keeps the page a document.

**Rejected: a pane with no mark at all.** Tried next. On a long file with
several changes, the reader could not tell where the next one was.

**Rejected: a pane that scrolls on its own.** On a long file the reader then
looks for the place twice.

**Rejected: `ammonia` to clean raw HTML.** It brings an HTML parser into the
binary to keep tags that a design document seldom needs. Raw HTML is shown
as text instead.

**Cost.** One crate, `pulldown-cmark`, and two routes. The body of a comment
keeps `marked`, so two engines render Markdown, and they can differ on an
edge case. To render the body of a comment on the server is a separate
decision.

## 2026-10-27 — Each change carries its line counts

The reader wants the author and the lines added and removed of each change,
in the series pane and in the change bar. The author was already on
`ChangeSummary`. The line counts were not, and the series pane holds no file
list for a change that is not open.

**Decision.** `ChangeSummary` gets `lines`, the lines that the commit adds
and removes against its first parent. One `git log --numstat -M` call counts
a whole batch. The call finds renames and does not look for copies, because
the copy search reads the whole tree and this call runs at every load. So a
copied file counts as an added file in the series pane. A merge gets `null`,
because its diff depends on the base that the reader picks.

The change bar does not read `lines`. It adds up the file list on the
screen, so its counts follow the base and the whitespace option. The commit
message is not counted in either pane.

## 2026-10-29 — A word that the agent answered stays as it was

The reader could edit a remark after the agent had answered it. The edit
rewrites the question under its answer, and the thread no longer reads the
way it happened.

**Decision.** The interface drops Edit on each remark and reply of the
reader above the last answer of the agent, and Delete on each such reply.
The Delete of the remark stays, because it deletes the whole thread with
its answers. A reader who wants to say more writes a reply.

The server still accepts such an edit. `author` is a label and not a
permission, so a refusal there would stop nobody.

## 2026-10-29 — A Gerrit remark on the message keeps its line

A remark posted on Gerrit on a line of `/COMMIT_MSG` stood at the top of the
message. Gerrit counts its header in the line number. qreview drops that
header since the entry of 2026-08-22. So section 6.3 of the design read every
such remark as a remark about the whole message.

**Decision.** The header has a length that the commit gives: one line per
parent, then `Author`, `AuthorDate`, `Commit`, `CommitDate` and a blank line.
qreview reads the parents of the patch set and subtracts that length. A
remark on the header stays a remark about the whole message. So does a remark
on a version that is not in the clone, because its parents cannot be read.
Nothing in the storage format or the export moves.

## 2026-10-30 — Fix the whole series

Fix asked the agent to correct the change on the screen, and nothing more.
A reader who reviewed a series pressed Fix once per change and waited for
each fix to end. Copy already worked on the change or on the series.

**Decision.** Fix comes in the same pair as Copy: **Fix this change** and
**Fix the series**, on `a` and `A`. `POST /api/series/fix` writes a `fix`
event with an empty key. An empty key already names the whole series on a
`refresh` and an `idle`. The task of the agent carries the same empty key,
and the page and the terminal say that the agent fixes the series.

The dialog of the series lists the open threads of every change, under the
subject of each change. A thread anywhere in the series that waits for the
reader stops the request, because the agent leaves such a thread alone.

The agent makes one fixup commit per commit that it corrects, then runs one
rebase. One rebase rewrites the series once, and the reader sees one new
version of each commit.

Nothing in the storage format or the export moves.
`POST /api/changes/:key/fix` keeps its meaning.

## 2026-11-01 — The blame of the left side

A reader who reviews a change asks who wrote the code that it changes, and
why. Gerrit answers with a blame column beside the diff. qreview had none,
so the reader ran `git blame` in a terminal, on a commit that they had to
name.

**Decision.** A blame column on the left side of the diff, drawn the way
Gerrit draws it, behind a **Blame** button and `b`. Section 3.7 of the
design holds the rules.

- The left side only. The lines that the change adds are its own work.
- `git blame --incremental` on the commit of the left side, with no option
  of its own, so that the configuration of the user applies.
- The whole file, once for the run. A blame of the lines on the screen
  alone saves 30 to 40 percent, and each context that the reader opens
  would cost one more call.
- In two parts, decided on 2026-11-02. A catalog of 39 000 lines took 15
  seconds, and the column showed nothing until the end. The lines of the
  series come first, from a blame that stops under the series: 0.03
  seconds. The other lines come from the blame of the commit under the
  series, which every change of the series shares. On the catalog, the
  two parts give what a plain `git blame` gives, on every line.
- A route of its own, `GET /api/changes/:key/blame`. The interface asks
  for it after the diff, and only while the column is on, so the diff
  never waits for the history.
- A click on a line that a change of the series wrote opens that change,
  at that line.
- Decided on 2026-11-03: a line that opens something is a link in full ink,
  and a line that opens nothing is quieter. The first version drew every
  line in full ink, so a reader could not tell which lines open. A line of
  the series was a button, which the menu of the browser cannot open in a
  new tab.

Nothing in the storage format or the export moves.

## 2026-11-01 — A line of the blame opens its change on Gerrit

Most lines of a blame come from commits older than the series, and those
commits went through Gerrit. Their review holds the reason for the code,
and a line of the blame led nowhere for them.

**Decision.** A line of a commit that Gerrit holds is a link to its change
on Gerrit. Section 6.5 of the design holds the rules.

- Gerrit is asked with `commit:` terms, and never guessed. A link built
  from the `Change-Id` alone would open an empty search for a commit that
  was never pushed.
- One query for the commits of the lines on the screen that the series
  does not hold, after the blame is on the screen. Decided on 2026-11-02:
  the first version asked about every commit of the file, 3 300 of them
  for a catalog, and the next file waited behind those queries.
- At most 25 commits for each query, and 30 seconds for it to answer.
  Decided on 2026-11-02: on one server, 5 commits took a second where 1
  took 12 ms, so groups of 100 stopped at the 5 second limit. A query that
  does not answer in time leaves its commits unknown, not absent.
- The answers are kept for the run. A refresh forgets them.
- A commit of the series opens in the review, whether Gerrit holds it or
  not, because the reader reviews it here.

Nothing in the storage format or the export moves.

## 2026-11-03 — A page wait sends back what it knows of the agent

An agent that arrived between two waits of a page woke no wait. The next wait of the page then held for up to 30 seconds, and the top bar said that no agent listened. The same gap kept "Agent connected" for up to 30 seconds after the agent left. A page has such a gap after each answer: it reads the comments that an event names before it waits again, and a page that loads has one too.

**Decision.** Each answer of `/api/events` carries `state`, a digest of `agent`, `working`, `left` and `task`. The page sends back the last one it got. If the state changed since, the wait answers at once. A party that sends no `state` waits as before, so `qreview wait` does not change.

Rejected: an event in the log for each arrival and each departure. A departure has no moment of its own: the grace runs out, and nothing runs then to write the event. `qreview wait` would also have to skip these events.

Nothing in the storage format or the export moves.

## 2026-11-05 — The diff between two patch sets marks what the rebase brought

Two patch sets on two bases differ by the work of the change and by what the rebase brought. The diff showed both the same way, and the file list counted both. Section 3.3 called it a known limit. The reader wants the behaviour of Gerrit.

**Decision.** qreview finds the hunks that the rebase brought the way Gerrit does, and treats them the way Gerrit does. Section 3.3 of the design holds the rules.

- The diff of the two parents is the rebase. Its hunks move onto each patch set through the diff of that patch set against its parent. A hunk that overlaps a change of either patch set is dropped, as Gerrit drops it.
- A hunk of the diff between the patch sets is due to rebase when it equals one of the moved hunks, on both sides. A hunk that the rebase and the change share is the work of the change.
- Its rows carry `rebase: true`, and the interface paints them in the colours of Gerrit: lavender for an added line, pale yellow for a removed one.
- The counts of the file list and of the diff leave those rows out.
- A file whose hunks are all due to rebase leaves the file list, unless the diff renames or copies it. The filter by the files that the two commits touch stays, and runs first: it is cheap, and it drops most of what a rebase brings before a hunk is read.
- Nothing is marked when the two parents are the same commit, or when one patch set is the parent of the other.

Like the one of Gerrit, the mark is best effort. A hunk that touches a change of the patch set is not marked, so a file that the rebase added and the change edited still reads as added in whole.

Rejected: a mark for each line rather than for each hunk. It marks more lines, but it disagrees with Gerrit on the same pair of versions, and Gerrit is what the reader compares with.

Nothing in the storage format or the export moves. A row of the API gains `rebase`, absent when false.

## 2026-11-06 — An AsciiDoc file can be read rendered too

A project that writes its documents in AsciiDoc had the diff alone. The
rendered pane of section 3.8 reads the same way for both languages.

**Decision.** The server renders an AsciiDoc file with `asciidoc-parser`
and `asciidoc-html5`, in the `secure` safe mode: an include becomes a link,
and nothing is read outside the blob. The option `source_locations` gives
the first line of each block. The tree of the parser gives its last one.
`syntect` colors a code block, as it does in Markdown. The marks, the
follow and the images work as they do for Markdown.

**The server cleans the HTML.** Here the converter writes the tags, not
qreview, and a `++++` block or an attribute value lets raw HTML through.
The server cleans the output with `ammonia`, from an allowlist: no script,
no style, no form, no media, no event handler. It removes `data-lines`,
`data-change` and `data-old` that come from the file, so a file cannot
fake a mark or a place. DOMPurify in the page stays the second lock.
A Markdown file keeps its own rule: raw HTML shows as text.

The decision of 2026-10-26 rejected `ammonia` for Markdown, where the raw
HTML is rare. In AsciiDoc it is a feature of the language, so a page that
keeps it needs a real parser.

**The API.** The field `markdown?: true` of a file becomes
`rendered?: true`, for any language that the server renders. The interface
ships in the same binary, so no older page reads the old name.

**Cost.** Three crates: `asciidoc-parser`, `asciidoc-html5` and `ammonia`,
with the HTML parser of `ammonia`. `asciidoc-html5` is at 0.2 and its
README still calls it a placeholder, but its code renders the documents
that the tests hold. Both AsciiDoc crates are pinned, and the tests of the
module catch a change in their output.

Nothing in the storage format or the export moves.

## 2026-11-06 — A Mermaid diagram is drawn in the page

A Mermaid block in a design document is a diagram, and its source reads
poorly. Mermaid draws in a browser only: it measures its text in the DOM.
So the server cannot finish this part of the page, against the rule of
section 3.8.

**Decision.** The server leaves a Mermaid block as a code block with its
lines and the class `md-mermaid`: a Markdown fence named `mermaid`, an
AsciiDoc `[mermaid]` block, or an AsciiDoc `[source,mermaid]` block. The
page draws the diagram in its place. If Mermaid cannot read the diagram,
the code block stays, with the error under it.

- `mermaid.min.js`, the build of Mermaid in one file, is a chunk of its
  own in `web/dist`. The binary carries it, and the page loads it only
  when a file holds a diagram. The page puts it inline in each frame: a
  frame of an opaque origin cannot load a script, and makes no request.
- Each diagram is drawn in a frame with `sandbox="allow-scripts"`: an
  opaque origin, with no access to the page, its token or its cookies. A
  Content-Security-Policy in the frame lets no request out. Mermaid runs
  with `securityLevel: 'strict'`, and a diagram cannot change that.
- The frame sends its height to the page, with a key that only the page
  and that frame know.

**Rejected: Mermaid in the page itself.** Mermaid lets HTML through in a
label, and the page holds the session token.

**Rejected: a diagram drawn on the server.** It needs a browser on the
machine of the reader, and the binary needs no runtime.

**Cost.** 5.5 MB of script in the binary, which grows from 11.4 MB to
16.9 MB. The release is compressed with gzip, so its download grows by
about 1.6 MB. A reader who opens no diagram never loads the script. Each
frame parses its own copy, so a file with many diagrams is slow to draw.

**Rejected: the files compressed in the binary.** The `compression` option
of `rust-embed` keeps the binary at 11.7 MB, but it brings `zstd-sys`, the
first library in C of the project, and the static build for musl would
then need a C compiler for musl.

Nothing in the storage format or the export moves.

## 2026-11-10 — `qreview wait` has no time limit by default

`qreview wait` ran out after 600 seconds. The skill told the agent to wait again each time. A user away for an hour cost the agent six turns, and each turn spent tokens to learn nothing.

**Decision.** `qreview wait` blocks until a request comes, with no time limit. `--timeout <s>` still sets one, for a check such as `qreview wait --timeout 1`. The skill no longer tells the agent to wait again on a timeout.

The server sees no change. The `wait` still asks `/api/events` again every 30 seconds inside one process, so the agent counts as listening as before.

Nothing in the storage format or the export moves.

## 2026-11-11 — qreview sends remarks to Gerrit as drafts

qreview served one use: the author reviews their own series before the push. Two other uses came up, and the tool did both badly:

- **Answering the reviewers.** The remarks of the reviewers were shown read only and counted nowhere. The author took them to an agent in another session, and wrote the answers in Gerrit by hand.
- **Reviewing a colleague.** The reader fetched and checked out the change by hand, and then copied each remark into Gerrit.

The concept said that qreview reads from Gerrit and never writes to it. That rule blocked both uses.

**Decision.** qreview writes to Gerrit, with three limits:

- It writes **drafts** and nothing else. A draft is visible to its author only. The reader publishes it in Gerrit, with the vote, as they do today. qreview never publishes, never votes and never submits.
- It writes **when the reader clicks Send**, and at no other time. The agent stages a remark for Gerrit, and the reader decides when it leaves.
- It writes **through the REST API**, with an authorization that a command of the reader gives. Section 6.6 of the design holds how qreview uses it without keeping it.

Beside this, qreview reads the threads of Gerrit through REST, with their ids and their state. An unresolved thread of a reviewer is work, like a remark of the reader: it is counted, exported, and the agent can fix it. Section 6.8 holds the rules.

The rest stays on ssh: the query, the patch sets, `git fetch`, and the commits of a blame. REST serves only what ssh cannot.

Settled while building Send, on 2026-11-13: Send shows only when a remark is staged. For Gerrit works without an authorization, and only Send needs one. `GET /api/gerrit/status` holds the state of REST, so `GET /api/session` never waits for the command of the authorization.

Settled while reading the threads, on 2026-11-13: `GET /api/changes/:key/posted` gives the published remarks only, with no `draft: true`. A draft of the reader that qreview sent is already a remark of the store, and showing it twice would count it twice.

`qreview <gerrit-url>` fetches a change and opens its review, on the server of the worktree. Sections 6.9 and 11 hold the rules.

**Why REST for the threads and the drafts.** The ssh query gives no comment id, no thread link and no resolved state. Without the id, a reply opens a new thread beside the thread of the reviewer and resolves nothing. `gerrit review --json` over ssh can post, but it publishes at once: it cannot write a draft.

**Why drafts.** A mistake of the tool, or of the agent, then reaches nobody. The reader reads every remark once more in Gerrit, where the colleague will read it, before it is public. This also lowers the cost of the one weak point: the agent holds the same session token as the page, so the server cannot prove that a click came from the reader. The send route refuses a request on the Unix socket, which is the only way in for an agent in a container.

**Why a command of the reader.** Gerrit moves to OIDC, which ends the HTTP password. `gerrit.auth.command` names a program that prints `{"authorization": "<value of the header>", "expiresIn": <seconds>}`: a token of OIDC or an HTTP password, from a refresh token, a keyring or a central service. qreview stores no secret, reads no secret from its own configuration, and gives none to the page or to the agent. The command runs at the first REST call, in the terminal where the reader started `qreview`, so it may ask a password or open a browser there. Only the configuration of the user may name it: a cloned repository must not choose a program that the server runs. Settled on 2026-11-19, when the move to OIDC was announced.

**Rejected:**

- **ssh only.** No threads and no drafts, see above.
- **REST for everything.** It would replace a query and a fetch that work, and a patch set would have to be rebuilt from the content of its files. qreview runs on the host, where ssh and `git fetch` are there.
- **Publishing directly.** The agent drafts the text, and one click would make it public under the name of the reader.
- **A password in the configuration of qreview.** A secret in a plain file, which a reader copies between machines and pastes into an issue.
- **The git credential helper, or environment variables that qreview reads.** They hold an HTTP password, which OIDC ends, and a keyring is a poor place for it. A command covers both, and a token too.
- **qreview as a client of the MCP server that Claude sessions will use for Gerrit.** qreview sends without Claude, when the reader clicks Send. An MCP client needs the protocol, its transport and its own OAuth, for four REST calls. Tools made for a model give no contract on the fields that a draft needs, such as `in_reply_to` and the ranges in UTF-16 units. The MCP server needs an authorization too, so the problem moves without going away. And a client shared with the agent weakens the rule that the agent never writes to Gerrit.
- **A login at the start of `qreview`, or a `qreview gerrit login` command.** A series with no Gerrit would ask for nothing it needs. And the server is another process: a command that keeps no cache, such as one that asks a password, could not give it to the server.
- **`curl -u user:password`.** Every local user reads the arguments of a process in `ps`.
- **An HTTP crate in the binary.** The tool already runs `git`, `ssh` and `curl` as child processes. A TLS stack would grow the static binary for one feature.

The store goes to format 5: a comment gains `gerrit`, and `parent` can name a thread of Gerrit. The export changes: it holds the open threads of the reviewers, and a review of a colleague's change opens with another request. The concept loses the non-goal "qreview never writes to Gerrit".

## 2026-11-13 — The export of a series that holds changes of colleagues

Section 9 said that a series of both kinds asks per change, and said nothing of a series of colleagues only, nor of the opening above the headings.

**Decision.** A series of the reader only keeps its opening. A series of colleagues only asks once for help, in the words of the change alone. A mixed series opens with a neutral sentence, and each heading says whose change it is and what to do. The fix route refuses the change of a colleague too, so a request that skips the page still fixes nothing.

**Rejected:**

- Asking per change in every series: a series of one kind would repeat one sentence under every heading.

## 2026-11-14 — A remark on the whole commit message stays on it

A remark about the whole commit message went out as `/PATCHSET_LEVEL`, so Gerrit showed it as a remark about the change, in the Reply box. The reader wanted it on `/COMMIT_MSG`, beside the message.

**Decision.** A remark about the whole message goes to `/COMMIT_MSG` with no line, as a remark on a file. Only a remark with no anchor still goes to `/PATCHSET_LEVEL`. Section 6.7 of the design holds the rule.

## 2026-11-14 — A staged thread sends its last word

The reader wrote a remark that asked the agent for a review, the agent answered, and the reader checked For Gerrit. The body of the remark went out, and the answer stayed here. The reader wanted the answer.

**Decision.** A staged remark sends the newest reply of its thread, or its own body when it has no reply. The page tags the reply that goes out. `qreview stage <id>` stages the thread itself, and writes the text of the agent as its newest reply, so one thread is one remark on Gerrit. For Gerrit starts clear in every box, also on the change of a colleague: the usual path is a remark, Save & ask, the talk, and then "put it on Gerrit". A staged remark stays on its patch set after an amend, so its thread still takes a reply on an earlier version, the one exception to section 5.7. Section 5.8 of the design holds the rule.

**Rejected:**

- **Moving the mark to the reply.** A reply in qreview has no place of its own, and every route that stages, counts and migrates reads the mark on the remark.
- **Copying the answer into the body of the remark.** The question of the reader would be lost.

## 2026-11-17 — The server says how to reach it in the git directory

An agent in a devcontainer cannot reach the server on the machine. The container has its own network, its own `/tmp` and its own `~/.local/state`. It shares the project only, at the same path. The study "qreview in a Devcontainer" compared five ways in.

**Decision.** Option E of that study, on by default. The server makes `<git-dir>/qreview/`, private to the user, with a second socket and a copy of its address. The commands look there first. This breaks the rule that the server writes nothing into the repository, for that one directory, which it removes at stop. The rule is updated in `CLAUDE.md` and section 1 of the design. Section 11 holds the rest.

**Rejected:**

- **An opt-in `--share` flag.** Every devcontainer would need it, and a forgotten flag looks like a server that does not run.
- **Mounting the store and the socket directory into each container.** It hands every container the tokens and the comments of every repository.
- **The loopback port through the network of the container.** A hole in its firewall to every service on the loopback of the machine.

## 2026-11-17 — A color theme is a CSS file in the themes directory

The interface had two palettes, light and dark, built into the stylesheet.
A user could not change a color.

**Decision.** Each `*.css` file in `$XDG_CONFIG_HOME/qreview/themes/`
defines one theme. The name of the file is the name of the theme.
`ui.theme` in `config.json` picks `system`, `light`, `dark`, or the name of
a theme file. The Preferences panel lists them all, and it writes
`ui.theme` only.

A theme file is a strict subset of CSS: one `:root` block and comments.
`color-scheme: light` or `color-scheme: dark` names the built-in palette
that the theme starts from. Each other declaration replaces one token of
that palette, with a hex color. The server parses the file with the
`cssparser` crate, which the lock file already holds. A file that holds
anything else is left out.

**A broken theme never stops the tool.** If a theme file cannot be read, or
`ui.theme` names no theme that loaded, the server writes a clear error in
its terminal and falls back one layer: from `.qreview.json` to the files of
the user, then to `system`. A repository may name a theme, but themes are
read from the directory of the user only, so a repository cannot bring
colors of its own. The error names the file and the line, or the value and
the themes that loaded. The rest of the configuration still refuses to start
on an error: a theme changes only the colors, and the review works without
it.

The server keeps only the map of tokens, and the page builds its rule from
that map. The text of the file never reaches the page. A theme is thus as
safe as a list of colors, while it is still written as CSS: an editor shows
the swatches and accepts comments.

Its name comes from the file, so two themes cannot share a name, and a
theme is shared by copying one file. The `grammars/` directory of the user
already works this way.

The rule "nothing at run time reads a file that the binary does not hold"
does not move. Its exception already names the configuration, and the
themes directory is part of it.

**Rejected: a JSON file per theme.** It is safe and needs no new parser,
but it has no comments, and an editor shows no swatch.

**Rejected: any CSS, sent to the page.** The page holds the session token.
`url()`, `image-set()`, `@import`, `@font-face` and attribute selectors can
each send a part of the page to another host, and CSS keeps adding forms.
A list of forbidden forms would never be complete. Free selectors would
also make each class of the interface a contract with the user.

**Rejected: themes inside `config.json`, under `ui.themes`.** To share a
theme, a user has to copy a part of one file into another one by hand.

**Rejected: every `*.json` file of the configuration directory as a layer
of the user.** It mixes themes with the other settings, and a stray file in
the directory could set any key.

**Deferred: fonts and line height.** A theme sets colors only. A hex
color is the only value that needs no grammar of its own to be safe, and
each token that a theme may set is a contract with the user. `--code-font`,
`--code-line` and an interface font can come later, each with a strict
check of its value.

**Rejected: refusing to start on a broken theme.** It is the rule for the
rest of the configuration, but a typo in a color would block a review.

**Cost.** A user who expects full CSS gets an error and the system
palette. The error must name the line and say what the subset allows. The
error is in the terminal only, so a user who does not look there sees the
system palette and no reason. An older binary ignores the themes
directory, and it accepts any string in `ui.theme`, so it shows the system
palette.

Nothing in the storage format or the export moves.

## 2026-11-20 — qreview ships color themes, and a file of the user wins

A theme existed only as a file of the user, so a reader had to find an example and copy it before they saw a single theme. The accessible themes matter most: a reader with red-green color blindness cannot read a diff that relies on green and red.

**Decision.** The binary carries a set of theme files in `crates/qreview/themes/`, read with `include_str!` as the bundled grammars are. They are parsed at startup by the same parser as a file of the user, and a test parses each one, so a bundled theme that breaks the subset fails the build. The set:

- `colorblind-light`, `colorblind-dark`: blue and orange for the diff, not green and red.
- `high-contrast-light`, `high-contrast-dark`.
- `solarized-light`, `solarized-dark`, `github-light`, `github-dark`, `gruvbox-light`, `gruvbox-dark`, `catppuccin-latte`, `catppuccin-mocha`, `one-light`, `nord`, `dracula`, `tokyo-night`.
- `night`, `paper`, `gerrit-dark`, which were examples until now.

Each file names the palette that it follows and its license in its header comment. All of these palettes are under the MIT license.

**A file of the user wins over a bundled theme of the same name.** It replaces the whole theme, not token by token, so a user adjusts a bundled theme by copying its file into the themes directory. A user file of that name that does not load is left out and said in the terminal, as any broken file, and the bundled theme stays in the list.

`system`, `light` and `dark` stay the only built-in values that name no file. A bundled name is not reserved.

`ui.themes` in the answers carries the bundled themes too. Each theme gets a `bundled` flag, so the panel lists the themes of the user apart from the bundled ones. A user file that replaces a bundled theme counts as a theme of the user.

`examples/themes/` goes away: its three files are bundled now, and the README points to `crates/qreview/themes/` as the place to copy a theme from.

**Rejected: refusing a user file with a bundled name.** A user who wants one color changed would have to rename the theme, and lose the name that they know.

**Rejected: merging a user file into the bundled theme token by token.** Two files would then decide one theme, and a token that the user removes from their copy would come back from the bundled one.

**Deferred: a gerrit-light theme.** The built-in light palette already follows Gerrit, so the theme would add nothing.

**Cost.** Each bundled token is now a contract twice: with the user files and with the bundled files. A renamed token must be renamed in each bundled file, and the test of the parse catches one that is forgotten. The answers of the session grow by about 20 small maps.

Nothing in the storage format or the export moves.

## 2026-11-17 — The threads of Gerrit that wait come first

The first review of comments from Gerrit showed the problem. Two reviewers left a thread and a -1 on a change. The list of comments did not show the thread, and it showed the done remarks of the review instead. The row of the change said `· 1 ✎`, and nothing told that the one was a reviewer.

**Decision.** The list of comments becomes the list of what is left to handle, titled **To handle**. It opens with the threads of Gerrit that wait, and counts them. The open remarks follow, those staged for Send included. The done, the sent and the previous remarks wait behind one click: the rule "a remark is never hidden" holds. The row of a change counts the threads of Gerrit apart. The `✎` counts on the changes and the files count what To handle lists, so a remark staged for Send counts there. Copy and Fix count the work of the agent alone. Section 6.8 of the design holds it.

## 2026-11-17 — The page says what the server waits on, and shows the trace

On a slow link, the first read of the threads of Gerrit took 19 seconds, and the page showed nothing in that time. Only a run with `--trace` told why, and a reader does not restart a review to learn it.

**Decision.** The server keeps the last 2000 lines of the trace in memory, `--trace` or not, and the slow calls say when they start. The page shows a quiet chip in the top bar while a slow call runs for more than 300 ms, and a Trace window, opened from the version, streams the lines. Two routes serve them, `GET /api/activity` and `GET /api/trace`. A line costs a string, which is nothing beside the child process that it describes. Section 11 of the design holds it.

**Rejected:**

- **Lines only with `--trace`.** The reader who needs them is the one who did not start with it.
- **A message per slow call through the events.** The events are for the agent and the reader; a poll of one cheap route each second carries no state to keep in step.

## 2026-11-17 — Apply a thread of Gerrit

The skill `apply-review`, which answers a Gerrit review without qreview, asks the reader for each comment whether to apply it, fixes the problem at every site of the pattern and not only on the line, and replies "Done, also in X and Y." Fix in qreview applied every clear request of a change at once, and closed each thread with a bare "Done".

**Decision.** A thread of Gerrit that waits, on a change of the reader, gets an **Apply** button beside Ask agent. It sends the event `fix` of the change with the id of the thread, and the agent fixes that thread alone. The procedure of the agent says to fix the pattern in the commit, to list the sites of other commits and of older code, to say the other sites in the reply, and to stage the reason of a reader who does not want the change. Fix this change and Fix the series stay for a reader who agrees with the whole review.

**Rejected:**

- **Apply on every remark.** The remarks of the reader already go to the agent through Ask agent and Fix; a third button on each card is noise.

## 2026-11-17 — The agent stages a remark on the change of a colleague

In a review of the change of a colleague, the reader wrote "This is a review, propose a better sentence". The agent answered with the sentence and a remark worded for the author, then asked "Tell me if you want it marked for Gerrit". The reader had to answer "Do a comment to be sent through qreview". The procedure said to stage only on a request, which fits the series of the reader, where a remark is talk with the agent. On the change of a colleague, a remark of the reader is meant for the author.

**Decision.** On a change whose `own` is false, the agent stages each remark for the author that comes out of its answer, in the same turn, with `qreview stage`. Its talk with the reader goes first, in a plain reply. A question about the code that gives no remark for the author stages nothing. The agent's own review of such a change is staged too, by `qreview comment` itself: the agent ran `/is-review` with its own instruction, which left out `--gerrit`, so a rule in the procedure alone does not hold. Where Gerrit does not hold the version, `comment` writes a plain remark. For Gerrit still starts clear in the box of the reader, and only Send makes a draft on Gerrit.

**Rejected:**

- **For Gerrit ticked by default on the change of a colleague.** The reader often writes a remark to ask the agent first; the text that goes out is the agent's wording, not the first remark.

## 2026-11-18 — A question of the reader on Gerrit waits for the author

The reader sent a question to Gerrit on the change of a colleague. Its thread came back unresolved, so it counted as work in To handle. To clear it, the reader ticked Done. The Done box of a thread of Gerrit stages a reply `Done` that resolves it. That reply would have closed the question before the author answered. The thread folded, so the reply was hidden, and Send the series counted one more remark than the reader could find.

**Decision.** A thread of Gerrit waits for the reader only when its newest comment is of somebody else. The reader is the account with the email `user.email`, or the account that `GET /a/accounts/self` gives, by email or username. The thread carries `waits`. Only a thread that waits counts as work: in To handle, in the counts, and in the export. A thread with a reply staged for Send never folds on its own.

**Rejected:**

- **Done as a mark that stays in qreview on a thread of Gerrit.** On a thread that waits for the reader, Done is the Done of Gerrit, which the author of the change needs. Once a question of the reader no longer counts as work, nothing asks the reader to tick it.

## 2026-11-18 — Delete and Clean keep the comments on disk

Delete and Clean erased the comments from the file of the change. The reader wants them kept: to restore one by hand, and to study the reviews later.

**Decision.** Format 6 of the change file adds `deleted`, a list apart from `comments`. Delete and Clean move each comment there, with `deletedAt`, `deletedBy` and `how` (`delete` or `clean`). Nothing reads the list. A restore is a move back into `comments` by hand, with the server stopped. A format 5 file reads as one with no deleted comment. An older qreview refuses a format 6 file, as for each format.

**Rejected:**

- **A `deleted` mark on each comment, in `comments`.** Every reader of `comments` would have to skip it: the page, the export, the counts, the threads, the moves of a migrate. One reader that forgets shows a deleted comment again. A list apart needs no reader to change.
- **A `qreview restore` command.** The reader asked for a manual operation. A command can come when a restore is frequent.

## 2026-11-19 — A draft of the agent names the agent

Gerrit shows each draft under the name of the reader, who sends it. The author of the change cannot tell a remark of the agent from a remark of the reader.

**Decision.** The agent names itself in its wait: `qreview wait --agent <name>`. The server keeps the newest name in memory, and writes it as `agentName` on each comment of the agent. Each wait sends the name, so a server that restarts learns it again at the next wait. When qreview sends a draft whose text the agent wrote, the `message` starts with the line `From <agentName>:`, or `From the agent:` without a name, and a blank line. The text that goes out is the newest reply of the thread, so the author of that reply decides. The store keeps the text without the line, so the page and the export do not change. A remark of the agent that the reader edits keeps its author, and keeps the line. The field joins format 6, which no release has written yet.

**Rejected:**

- **The agent writes the line in its text.** The page would show it on every remark of the agent, in the series of the reader too, where nothing goes to Gerrit. And the procedure of the agent can forget it.
- **`From Claude:` for every agent, or `Claude` when `CLAUDECODE` is set.** qreview works with any agent, and the binary must not know one by name.
- **`QREVIEW_AGENT` in the environment.** Each user must set it once. The procedure of the agent already runs `wait` at each turn.
- **`--agent` on each command that writes.** The agent can forget it on one command, and that draft goes out unnamed.

## 2026-11-20 — A configuration of the site, named by a variable

A team deploys one `gerrit.auth.command` for every reader, and will replace it when Gerrit moves to OIDC. The team keeps the script on a shared disk, and loads a common shell profile for everyone, but cannot write in the home of each reader. qreview read only the file of the user and the file of the repository.

**Decision.** `QREVIEW_SITE_CONFIG` names a configuration file, read after the defaults and before the file of the user. It holds every key that a user file holds, `gerrit.auth` included: a reader controls their environment as they control their home. A user file overrides it key by key. A file that cannot be read, such as a share that is not mounted, gives a line on standard error and stops nothing. The tests remove the variable from their environment, so a site command never runs in a test.

**Rejected:**

- **A variable per key, such as `QREVIEW_CONF_GERRIT_AUTH_COMMAND`.** The command is a list, which a variable holds only through a parsing of its own. Each key needs a name, and a new shared setting needs an edit of the shell profile.
- **`XDG_CONFIG_DIRS`.** It is the standard for this, but a common profile that sets it changes where every other program looks for its configuration.
- **A fixed path such as `/etc/qreview/config.json`.** The team cannot write there on every machine.

## 2026-12-01 — Fix works on the change of a colleague

A reader took over the series of a colleague: they checked it out, rebased it, and reviewed it in qreview. Fix the series answered "The series has no open thread", and Fix this change was hidden, because the colleague was still the author of each commit. The export asked the agent for help with a review, and said not to change the code. The reader had to ask the agent in a thread to apply the remarks.

**Decision.** Fix, the fix route, Apply on a thread of Gerrit, and the export no longer look at `own`. The reader decides whether to amend a change or to send remarks to Gerrit. The export asks for a fix on every change, and a series asks once. This replaces the part of the decision of 2026-11-13 about the export and the fix route. `own` still decides the staging of the agent on the change of a colleague (2026-11-17).

**Rejected:**

- **A "Take over this series" switch in the page.** It needs a stored state, a new format of the store, and one more control. Both buttons on every change say the same with no rule.
- **Keeping the rule, and telling the reader to reset the author.** `git commit --amend --reset-author` on each commit takes the credit from the colleague.

## 2026-12-01 — A change belongs to its committer

The agent stages its remarks for Gerrit without a request on the change of a colleague (2026-11-17). A change was the reader's own when its author email equalled `user.email`. A reader who takes over the series of a colleague keeps the colleague as author, so the agent staged remarks that the reader meant as work.

**Decision.** `own` compares the committer email with `user.email`. A rebase, an amend or a cherry-pick makes the reader the committer and keeps the author. A change fetched from Gerrit keeps the uploader as committer, so the review of a colleague stays as it was. The walk of the series still stops at a commit of another author.

**Rejected:**

- **A "Take over this series" switch in the page.** It needs a stored state, a new format of the store, and one more control.

A known miss: when the reader clicks Rebase in the interface of Gerrit, Gerrit can make the reader the committer of the change of a colleague. The agent then stages nothing without a request on it, and the reader ticks For Gerrit.

## 2026-12-02 — A new version follows the last one, as on Gerrit

`qreview migrate --from <old>` refused when `<old>` already had a next version. A reader who dropped an amend and amended `<old>` again could not migrate it a second time, and nothing removed the link (issue #57).

**Decision.** The new commit follows the last version of the chain that starts at `<old>`. The dropped commit stays a patch set between the two. Gerrit does the same: it never removes a patch set, and it adds a new one after the last. The threads of the last version move to the new one, and the threads written on `<old>` since move too. The answer of `migrate` gets `after`, the commit that the new one follows, only when it is not `<old>`. No flag, no new command. The storage format does not change.

**Rejected:**

- **`--replace`, which takes the dropped commit out of the chain.** Its threads would come back to `<old>` first. A patch set would disappear from the review, which Gerrit never does.
- **A command that clears the next version.** Two steps for the agent, and one more command in the CLI and the procedure.
- **Replace a next version that `HEAD` no longer reaches, without a flag.** It also removes a patch set, and an agent that names the wrong `--from` cuts a live version out of the chain.

## 2026-11-23 — The page shows the change the way Gerrit does

A reader of a rebased series opened the local version and saw no Gerrit remark. The remarks were on patch set 1, and the page did not say so. The patch set sat in a dropdown under the name `Local`.

**Decision.** Four changes to the page, with the layout of the change page of Gerrit:

- A Change Info block shows the number with its link, the status and the owner. It also shows the repository and branch, the topic, and the count of the remarks.
- The patch sets are called `Patchset N`, the Gerrit word, and each one carries the count of its remarks.
- If an older version holds remarks and the version on the right holds none, the patch set bar names that version. It offers to read the right one against it.
- Each file in the list shows the count of the Gerrit remarks on the versions on the screen.

The API gets two read-only fields, both read from the ssh answer that qreview already has. No new query is sent:

- `posted` on each patch set of `GET /api/changes/:key/patchsets`.
- `project`, `topic` and `owner` on the `gerrit` block of the same answer.

Nothing is removed or renamed. Nothing in the storage format or the export moves.

## 2026-11-24 — A Gerrit-like layout, as an option

A reader who comes from Gerrit knows its change page and its diff page. qreview shows the series in a sidebar and opens the first file at once. That reader must learn a second layout.

**Decision.** `ui.layout` picks the layout: `classic`, the default, or `gerrit-like`. The Preferences panel shows the same names. The classic layout does not change. The Gerrit-like layout follows the two pages of Gerrit, as section 8.3 of the design describes:

- The change page: the Change Info, the whole commit message and the relation chain on top, then the patch set bar, and two tabs, Files and Comments.
- A file table with the columns of Gerrit. No file opens by itself. A click on a row opens its diff under the row, and a click on the name of the file opens its page.
- The Comments tab lists every thread of the change, with Unresolved and All, as Gerrit does.
- The page of one file, as the diff page of Gerrit, with Prev, Up and Next, and the keys `[`, `]` and `u`. It is `view=file` in the fragment.

The layout follows the behavior of Gerrit, not its code: qreview shares no code, style or icon with Gerrit, and the README says so.

The panel writes `ui.layout` to `config.json`, as it writes `ui.diff`. A release from before the key refuses a `config.json` that holds it. A user who runs such a release beside this build keeps the layout out of `config.json`, or sets it in `.qreview.json`. Nothing in the storage format, the API routes or the export moves.

**Rejected:**

- **The Gerrit-like layout in place of the classic one.** It removes the sidebar that current readers use.
- **A button that folds the change page away over the diff.** It gives the diff the window, but not a page of its own: no file picker, no Back, no Up. The page of one file does what Gerrit does.
- **A file of its own, such as `layout.json`, or a lenient `config-experimental.json`.** An older release could read `config.json` again. But each needs its own reader, and the second one makes an exception to the rule that a key nobody knows is refused. The cost falls only on a user who runs two versions at the same time.
- **The browser storage, as for `qreview.side`.** The choice would follow the browser, not the user, and the panel would save one preference unlike the others.

## 2026-12-02 — The diff and the patch sets follow Gerrit

A reader who comes from Gerrit compares what qreview shows with what Gerrit shows. A side-by-side probe against a local Gerrit 3.14 found twelve differences in the diff and in the patch sets.

**Decision.** qreview follows Gerrit on these points:

- **Threads are counted, by state.** Each patch set gives `posted`, its threads, and `unresolved`, those that wait. Over ssh, which links no reply and gives no state, each remark counts as a thread and `unresolved` is absent.
- **An unresolved thread is carried to the newer patch sets**, as Gerrit ports it, with `ported: true` on the remark. Over ssh nothing is carried, because no thread has a state.
- **A remark on a range marks its characters**, and its card stands under the last line.
- **A change of mode is shown**, with the old and the new mode.
- **Whitespace:** the tab width is 8 by default, trailing whitespace and tabs are marked, and the reader can ignore trailing whitespace only.
- **The words** of a few messages follow Gerrit.

Over ssh, a remark keeps its place on the new side. Without REST, qreview cannot know the side, and the new side is the right one more often. The Gerrit status says what REST adds, so the reader knows why.

**Kept as qreview does it:**

- **Words, not characters, are marked in a changed line.**
- **Copies are detected.** Gerrit shows a copy as a new file.
- **A file that the rebase changed shows the lines of the rebase** between two patch sets, in their colors. Gerrit shows no diff there.
- **No `/COMMIT_MSG` header.** The change info already says who and when.
- **A change is marked reviewed, not each file.**

**Rejected: Gerrit's `LEADING_AND_TRAILING` whitespace level.** git has no option for it, and qreview must agree with git in the terminal, `diff.algorithm` included.

Nothing in the storage format or the export moves.

## 2026-12-03 — An image of the change is drawn

A change to an icon or to a diagram went through review unseen: the page said only that a binary file has no diff. Issue #65 asks to show the image, as Gerrit does.

**Decision.** The design says it in section 3.9:

- A file entry carries `preview: "image"` when its extension names an image type. The server decides, by the same rule as the blob route.
- The blob route takes `side=old` and `base`, so it serves the left side of the diff too.
- A binary image is drawn in place of its diff. An SVG keeps its text diff, and Show rendered draws it beside the diff.

The new field is absent from a file that is not an image, so the export and the storage format do not move.

**Rejected: decide by the extension in the browser.** The server already holds that rule for the blob route. Two copies of one rule end up disagreeing.

## 2026-12-03 — An HTML page is drawn, with no script and no network

A change to an HTML file, such as a report template or a page of the docs, reads better drawn. It came with the images of issue #65, with a warning.

**Decision.** The design says it in section 3.10:

- A file entry carries `preview: "page"` for `.html` and `.htm`.
- The blob route serves the page with `sandbox; default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:`.
- The pane draws it in a frame with an empty `sandbox`, under a warning that says what does not load.

**Rejected:**

- **Allow scripts in the frame.** A page of the repository is code that nobody reviewed yet, and a script in it could reach the network.
- **Load the styles and images of the tree.** The page would need the blob route for any file type, and a relative address inside the frame does not resolve to that route.

## 2026-12-03 — qreview can start the agent, in a terminal pane

The reader ran the agent in one terminal and qreview in another, and went from the page to the terminal and back for each answer. A reader wants the agent beside the diff, in the same window.

**Decision.** qreview can start one agent as a child process, in a pseudo-terminal, and the page shows that terminal in a pane on the right. The configuration names the command, as a plain argument list. Nothing starts without that command, and nothing starts on its own unless `agent.autostart` is true; it is false by default. The page starts and stops the agent. When qreview stops, it stops the agent too.

The pane is a terminal (xterm.js), not a chat drawn by qreview. The agent then looks exactly as it does in a terminal, and any agent with a command line works, with no code for one vendor.

The agent finds the server as any agent does: its `qreview wait` reads `server.json` from its working directory, which is the top of the worktree. Threads, asks and fixes work as section 5.5 of the design says.

This revisits *The review is a conversation with an agent* (2026-10-03), which rejected qreview starting `claude` for three reasons:

- **The tool would write the working tree through the agent.** The server still writes nothing more. The agent writes the tree, exactly as it does in a terminal that the reader opened. The rule of the server stays the same, and now says that a child process of the server is not the server.
- **One vendor.** The command is any argument list, so any agent works.
- **The code goes to a network service.** Only a reader who names the command, in a file of their own, sends it there, as they do when they start the agent themselves.

**Only the site or the user file may name the command.** A `.qreview.json` that sets `agent` is refused, the same rule as `gerrit.auth`. A repository must not run a program on the machine of a reader who opens it. The panel of preferences shows the command and never writes it.

**The routes that drive the agent are refused on the Unix sockets.** An agent in a sandbox reaches the server there, and must not start or type into an agent outside its sandbox. The terminal stream also checks the `Origin` of the page.

**The agent outlives the page, not the server.** A closed page leaves the agent running, as it leaves the server running (section 1 of the design). The server keeps the last output in memory, so a page that comes back shows the screen again. When the server stops, it sends `SIGHUP` to the process group of the agent, then `SIGKILL` after 3 seconds.

**Kept as it was:** an agent in a terminal of its own still works, and is still the way for an agent that must start qreview itself.

Rejected:

- **A chat drawn by qreview, over the Agent Client Protocol.** qreview would have to draw the permission prompts, the tool calls and the diffs of each agent. Claude speaks the protocol only through a separate adapter, which needs Node beside a tool that ships as one file. The child process sits behind a small boundary, so this can come later.
- **Autostart by default.** An agent sends the code to a network service, so the reader must ask for it once.
- **Several agents at once.** One agent per server is enough for one reader and one series.

## 2026-12-03 — The agent works on the change that the reader reads

With `qreview <gerrit-url>`, the series is not the checkout. The agent in the pane starts in the worktree, so to it "the commit" was `HEAD` and "the code" was the files on disk: both belong to another branch. A review skill, run with no argument, reviewed `HEAD` and read the files of that branch. The same happens on the series of `HEAD`, when the reader looks at a commit under the top.

**Decision.** The page tells the server which change and which version it shows, each time the reader moves. The server keeps it in memory. `qreview target` prints it, with the series and the `HEAD` of the worktree. `qreview skill` tells the agent the rule for every request, its own and those of another skill: "this commit" is the version that the page shows, the agent reads it from the object database with `git show <sha>:<path>`, and never from the disk, and it passes the sha to a skill that takes a commit.

**The findings of another skill are remarks.** A review skill reports problems and proposes fixes. The agent writes each one as a remark with `qreview comment`, on its line, and changes no code. The rule above all others of the procedure holds: the code changes in a fix only.

**No skill of another vendor changes.** The procedure of qreview drives the session, so any skill that takes a commit works.

Rejected:

- **Two modes, a review mode and a development mode.** One rule covers both: on the series of `HEAD`, a commit under the top is not the files on disk either. The Fix buttons stay in both cases.
- **The agent in a checkout of the reviewed commit, under `<git-dir>/qreview/`.** Every skill would work unchanged, but it costs a checkout of the repository for each review, and the server would write a working tree. In a series of several changes, `HEAD` would still be the top only.

## 2026-12-07 — A file pane in the Gerrit-like layout

Readers of the Gerrit-like layout miss the file list of the classic layout. On the change page, the file table scrolls away under an open diff. On the page of a file, only the picker of the header lists the files. The classic pane is no answer either: it mixes the series and the files.

**Decision.** The Gerrit-like layout gets a pane on the left with the files of the change, and no list of changes. A click on a file opens its page. Under the files, the pane shows the comments to handle, the same list as at the foot of the series pane. A click on a comment opens the page of its file. Below 50em of the window, the pane is a drawer.

**One choice per page.** The change page lists the files already, so the pane starts closed there, and open on the page of a file. The button of the top bar changes the choice of the page it stands on only, and the browser keeps it. So the pane follows the page by default, and never overrides what the reader chose. The width is the one of the series pane.

Nothing in the storage format, the API routes or the export moves.

Rejected:

- **One choice for both pages.** The pane would hide or show itself on each move between the pages, against the last choice of the reader.
- **A preference in `config.json`.** The fold button already gives the choice, and a key would make an older release refuse the file.

## 2026-12-18 — Gerrit through the agent, without `gerrit.auth.command`

Many readers run qreview next to an agent that already holds credentials for Gerrit, such as a Gerrit MCP server of the Claude Code session. Without `gerrit.auth.command`, qreview read only what an anonymous reader may, and Send sent nothing.

**Decision.** Without an authorization that works, the agent does the work that needs credentials. See section 6.10 of the design.

- Send hands the staged remarks to the agent that listens, with an event `send`. `qreview wait` gives the agent each draft as a `CommentInput`, built by the same code as a send over REST. The agent creates each draft with its tools, and reports it with `qreview sent`. The remark then reads `sent`, as after a send over REST.
- `qreview feed` gives qreview the comments and the drafts that the agent read on a change. They stand in for the anonymous read.
- Credentials that work always win: with them, nothing goes through the agent.

**Only the reader sends.** The send route still refuses the Unix socket, and the server refuses a report on a remark that the reader did not hand. The procedure of the agent forbids it to publish or to vote. The draft stays the lock of section 5.8.

**Nothing in the storage format moves.** The handed remarks and the fed comments live in memory. A restart forgets them: the remarks stay staged, and the agent feeds again. The format of the export does not move. A fed thread that waits for the reader is in the export, as a thread that REST reads is.

**2026-12-21: what the reader sent, once, in one wait.** The server keeps each draft as it was built at the click, so a reply written later changes nothing that leaves. A Send leaves out the remarks that the agent holds, even when it names them, unless it says `again`: a page that missed a Send does not hand them twice, and only a Send that says `again` hands them again. The route of the series takes the `ids` and `again` of the route of a change, and hands every change at once, so one request gives the agent the whole Send in one wait.

Rejected:

- **A new state `handed` in the store.** It would need a format bump and a migration, for a state that lasts seconds. A remark that the agent never reports stays staged, and the reader sends it again.
- **The server calls the MCP server itself.** qreview would hold a second client and its credentials, against the rule that qreview holds no secret. The agent already holds both.
- **The agent sends with a command of its own.** The reader would no longer decide what leaves. The event of a click keeps that decision on the page.
