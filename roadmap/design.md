# Design

The architecture, the data model, and the contracts. Read the part you touch
before you write code. If the code must contradict this document, stop and
report.

## 1. Process model

```
qreview [rev] [options]
    |
    |-- read the git context      (repository, series, changes)
    |-- read the configuration    (defaults, user, repository)
    |-- query Gerrit              (optional, ssh)
    |-- start the server          127.0.0.1:<random port>
    `-- open the browser          http://127.0.0.1:<port>/?t=<token>
```

One process, one binary, no runtime to install. The interface is inside the
binary. The process stops with Ctrl-C. A closed page does not stop it, so
an agent can go on. The server says in its terminal when the page opens.
It says when the page closes, with the URL to open it again, and when the
page comes back. The page counts as closed when no page has held a wait on
the events (section 8.3) for 3 seconds, so a reload is not a close. The
server also says when an agent connects, and when it disconnects, by the
rule of section 8.3 for an agent that listens.

On a terminal, a status line under these messages says how the review
stands now: the page (not open yet, open, closed) and the agent (absent,
connected, fixing the series, fixing or answering on a change named by
its subject, left).
The server redraws it every second, in place, and clears it when it stops.
In a file or a pipe, and under `--trace`, whose lines would break into it,
there is no status line: the messages are all there is. `NO_COLOR` takes
the colors away.

The server binds the loopback address only. It generates a random token at
startup. The first page request carries the token in the query string, and the
server answers with a session cookie. A request without the cookie or the
token gets 401. This stops another local user, and a page in another tab, from
reading the repository.

The token is also in `server-<worktree-id>.json` (section 11), a file only
its owner can read, so the commands of an agent in a terminal of the same
user reach the server. Another local user still cannot.

The server also listens on a Unix socket,
`/tmp/qreview-<uid>/<repo-id>-<worktree-id>.sock`, for the commands of an
agent. An agent in a sandbox runs each command in a
network of its own, where `127.0.0.1` is not the machine of the user, but it
shares `/tmp`. The directory is made with mode `0700` and refused when
another user owns it or others can enter it; the socket has mode `0600`.
The token is asked for there as on the port. The browser uses the port.

The server never writes to the working tree. It never reads it either. Every
commit, tree, and blob comes from the object database, so a series under
review does not have to be the checkout, and a dirty worktree changes nothing.
The only writes are `git fetch`, only when the user asks for a Gerrit patch
set, and `<git-dir>/qreview/`, where the server says how to reach it while it
runs (section 11).

Outside the repository, the server writes to Gerrit, and only drafts, and
only when the reader clicks **Send** (section 5.8). A draft is visible to
the reader alone, until the reader publishes it in Gerrit.

### 1.1 The agent as a child process

The server can start one agent, such as `claude`, when the configuration names its command (section 10). It never starts one on its own, unless `agent.autostart` is true. The page starts it, stops it and starts it again.

The agent runs in a pseudo-terminal, in a session and a process group of its own, with the top of the worktree as its working directory. Its `qreview wait` finds the server there, as an agent in another terminal does (section 11). `QREVIEW_PANE=1` in its environment tells its procedure that a server runs already. `QREVIEW_BIN` names the binary of the server, so the agent runs commands and reads a procedure of the same release, even when another release comes first on its `PATH`. A variable is used, not `PATH`, because the profile of a shell often rebuilds `PATH`. The server reads the output of the terminal and passes it to the page, and passes the keys and the size of the page back. It keeps the last 1 MiB of output, so a page that reloads shows the screen again.

The state of the agent process is `absent`, `running`, `exited` with its exit code, or `failed` with the reason, such as a command that is not on the `PATH`. It is not the state of section 8.3: a process that runs is not an agent that listens until it runs `qreview wait`.

A closed page leaves the agent running. When the server stops, it sends `SIGHUP` to the process group of the agent, and `SIGKILL` after 3 seconds. When the server dies without a stop, its end of the terminal closes, and the agent gets `SIGHUP`, as from any terminal that closes.

The agent writes the working tree, as it does in a terminal that the reader opened. It is a child of the server, not the server: the rule above holds for the server alone.

**The pane.** The page shows the terminal in a pane on the right of the review, in both layouts, behind a bar that the reader drags. Its header carries the state of the process and the buttons Start, Stop and Restart. Its colors come from the tokens of the theme (section 10), so every theme colors it with no new key. While the terminal holds the focus, every key goes to the agent, and the keys of the review do nothing. The reader moves the focus with the mouse: a click in the terminal gives it the focus, and a click on the review gives the focus back. The pane has no keyboard shortcut, so every key typed in the terminal reaches the agent. Without `agent.command`, the page shows no pane.

## 2. Layout

```
Cargo.toml            the workspace
crates/
  qreview/
    src/
      main.rs         the binary: arguments, server start, browser
      cli.rs          the arguments, clap
      lib.rs          everything below, so it can be tested without a process
      git/            the child process wrapper, the diff parser
      series/         the walk, the boundaries, the guess
      gerrit/         the remote URL parser, the ssh query, the fetch
      store/          the comment storage, the anchoring
      lang/           the extension map, syntect, the class output
      api/            the axum routes
      model.rs        the types that cross the wire
      testutil.rs     the repository fixture, test builds only
  xtask/              the release and changelog chores
web/                  the Vue application, built by Vite
  src/
  dist/               the Vite output, embedded by rust-embed
tests/                the integration tests of the binary
Makefile
```

The library and the binary are one package. A binary alone would make every
item that only a test calls look dead, and `-D warnings` would reject it.

`model.rs` holds every type that crosses the wire, with
`#[serde(rename_all = "camelCase")]`. The TypeScript shapes in section 4 are
the contract. They are written by hand in `web/src/api/types.ts` and pinned by
one snapshot test per route, so a Rust struct that changes shape turns a test
red.

The interface is served from `web/dist`, embedded by `rust-embed`. A debug
build reads the directory from disk, so `make dev` needs no rebuild of the
binary when a component changes.

## 3. The git model

### 3.1 Series

A series is the ordered list of commits under review. It is not resolved once.
It is a walk backwards from the head, loaded in batches, that stops at a
boundary and says which one.

The walk always follows the first parent. A second parent is another line of
history, and following it drags a whole branch into the review.

#### The first batch

0. Any revision works, not only `HEAD`. A remote-tracking branch, a fetched
   Gerrit ref, or an old tag are all valid heads for a series.
1. `--base <rev>` on the command line. The series is `<rev>..HEAD`.
2. A revision range argument, `<revA>..<revB>`.
3. A single revision argument. The series is that commit alone.
4. The upstream of the current branch, `@{upstream}`. The series is
   `@{upstream}..HEAD`.
5. The merge base with the integration branch. The name comes from the
   `.gerrit-branch` file **of the reviewed commit** when it has one, then from
   the configuration, then from `origin/HEAD`.
6. The merge base with the branch **Gerrit** says the change is on. Asked
   only when rules 4 and 5 answered nothing, or answered further than
   `series.maxCommits`.
7. No base resolves. The tool guesses. See below.

Rule 6 exists because `.gerrit-branch` names the *integration* branch. Work
pushed to a feature branch under it carries that same file, so rule 5 lands
far below the start of the series, and nothing in a clone can tell which
branch a change was pushed to. Gerrit can. A base within `maxCommits` is
trusted as it is, so a repository whose local rules work pays no round trip,
and a server that says nothing leaves the base rule 5 found.

A resolved base is never thrown away. The first batch loads at most
`series.maxCommits` commits of it (50 by default) and stops on a `batch`
boundary when the base is further, with the number of commits left on the
card. A base is where the series ends; a long one is read in pieces, and it
is always worth more than a guess.

#### The guess, when no base resolves

The guess is best effort and it says so. It loads at most
`series.guessMax` commits (10 by default) and stops at the first of these
signals:

| Order | Signal | Why it ends the guess |
|---|---|---|
| 1 | A merge commit | Another line of history starts here |
| 2 | A tag points at the commit | A release is a history boundary |
| 3 | A remote-tracking ref reaches the commit, and that ref does not reach the head | Work already on a branch of the server is rarely the series you are about to review |
| 4 | The author is not the author of the head of the series | The walk reached shared work |
| 5 | `series.guessMax` commits are loaded | The cap |

A ref that reaches the head reaches the whole series, so signal 3 skips it.
The branch a series is pushed to is exactly such a ref, and without this the
guess ends under the head of every pushed branch. Gerrit bounds a push with
the branch heads and never with the ref being pushed; this is the same rule.

Signal 4 compares against the author of the head, not against `user.email`.
A series belongs to whoever wrote its newest commit, and a reader reviews the
work of other people.

Signals 3 and 4 end the **first batch** only. They never end a later batch,
and they never draw a boundary card of their own. The reason is that both are
wrong often enough: a pushed commit can be under review, and a commit of
somebody else can sit inside a series. Once the reader has asked for more,
the count is the only bound left.

#### Loading more

Every stop carries a **Load up to 5 older** action. The batch size after the
first is `series.batchSize`, 5 by default, and the label carries the number
that is configured. The walk can still meet a boundary before it reaches the
count, so the label says **up to**.

Loading more is purely additive. It appends older changes to the list and it
never changes a diff that is already shown, because every change is diffed
against its own parent.

There is no refusal on a long series. The walk stops early and the reader
extends it. A wrong stop costs one click, and a wrong base used to cost a
restart.

#### Boundaries

A batch ends at a boundary card that names the reason:

| Boundary | The card shows |
|---|---|
| Merge | The subject, both parents, and the branch each one carries |
| Tag | The tag name and the commit |
| Resolved base | The base and the rule that found it |
| Guess cap | The number loaded and the signal that stopped the guess |
| Batch | The number loaded, and how far the base still is when one is known |
| Root | The history has no parent left |

Every card but the root also names the commit the button would load first:
its short hash and its subject. `boundary.commit` is that commit, and it is
not loaded yet.

A `batch` card under a known base carries `remaining`, and a second button,
**Load the rest (N)**. The end is a number there, not a walk, so reaching it
is one click. The number is on the button because a base that is wrong is a
base that is far, and the reader sees that before clicking.

The merge itself is loaded, and the walk stops **under** it. The card sits
below the merge in the list, and `commit` names the first parent of the
merge. The commits the merge brings in are another line of history, and
nothing loads them.

Every card carries **Load up to 5 older**, which follows the first parent. A
merge card also carries, when the second parent is not a remote branch,
**Follow the other parent**.

#### The work that is not committed

The tracked changes that are not committed are one more change, above the
newest commit. `git stash create` writes them into the object database, and
`commit-tree` makes a plain commit of that tree on `HEAD`. From there the tool
reads them the way it reads any commit.

| | |
|---|---|
| Key | `working-tree`, never a sha: the commit changes at every keystroke |
| Shown when | the series stands on the checkout, and the tree is dirty |
| Holds | every tracked change, staged or not. Never an untracked file |
| Has no | commit message to review, patch set, or `Change-Id` |
| Off with | `--no-worktree`, or `series.worktree` in the configuration |

The commit is stamped with a fixed date, so the same tree always gives the
same commit: a reload moves no sha on the screen and writes no second object.
Nothing shows that date. See `roadmap/stack.md`, 2026-08-27.

### 3.2 Change identity

The key of a review is the `Change-Id` trailer of the commit. It survives an
amend and a rebase, which is exactly what a comment must survive.

When a commit has no `Change-Id`, the key is `sha-<full commit hash>`. The
interface says so, because comments on that key are lost at the next amend.

### 3.3 Patch sets

A patch set is one version of a change. The sources, in the order the
interface lists them:

| Source | Where it comes from |
|---|---|
| Local | The commit under review, always the last patch set |
| `--prev <sha>` | A commit given on the command line |
| A declared link | A commit that `qreview migrate` named as the previous version of this one. See section 5.6 |
| Gerrit | `refs/changes/NN/CCCC/P`, fetched after the ssh query |

Each patch set carries its commit hash, its parent, its author date, and its
origin. The interface can diff any patch set against its own parent (the
default, the Gerrit behavior) or against another patch set.

Two patch sets on two bases differ by the work of the change and by what the
rebase brought. qreview marks the second the way Gerrit does:

- The diff of the two parents is the rebase. Each of its hunks moves onto
  the old patch set through the diff of that patch set against its parent,
  and onto the new one the same way. A hunk that overlaps a change of either
  patch set is dropped.
- A hunk of the diff between the patch sets is **due to rebase** when it
  equals one of the moved hunks, on both sides. Its rows carry
  `rebase: true`, and the interface paints them apart.
- The added and removed counts leave those rows out, in the file list and in
  the diff.
- The file list holds the files that one of the two commits touches against
  its own parent. Of those, a file whose hunks are all due to rebase leaves
  the list, unless the diff renames or copies it.
- Nothing is marked when the two parents are the same commit, or when one
  patch set is the parent of the other.

The mark is best effort, as in Gerrit. A hunk that touches a change of the
patch set is the work of the change. The interface labels the pair when the
parents differ.

### 3.4 Diff production

The diff comes from `git diff-tree -p --no-color -M -C
--find-copies-harder --full-index <base> <target>` with the algorithm from the
local configuration. The parser produces the structure of section 4.

The server does the whole job before it answers: it parses the hunks, computes
the intra-line word spans with the `similar` crate, highlights both sides with
`syntect`, and merges the two kinds of span into the rows. The browser
receives rows that it only has to paint. A large file therefore costs the
browser the text and nothing else.

### 3.5 The commit message

The commit message is one more file of the change, first in the list, under
the path `/COMMIT_MSG`. A path of a git tree never opens with a slash, so
this one collides with nothing. Gerrit uses the same name.

The text is the message of the commit and nothing else, from the subject to
the last trailer. Gerrit puts a header above it, with the parents, the
author, the committer and their two dates. This tool leaves it out. A local
review of your own series already shows the author and the commit in the
change bar, and the committer date changes at every amend, which would put a
false change in the message at every patch set.

What the message is read against depends on the base:

- **Against the parent**, the whole message is new. The parent carries
  another message, and a diff of the two says nothing about the work.
- **Against another patch set**, the two messages are diffed. This is where
  an amend of the subject or of the body shows.
- **Two messages that are the same** still make one hunk of plain lines. The
  reader opened the message to read it.

The message is not a blob, so two things read it from the commit instead:
the anchoring of section 5.3, and the excerpt of the export. A comment on a
line of the message is anchored by the hash of the line and its context, the
same way a comment on a file is.

`qreview list` does not print it. That listing says what work a change does,
and the message is not part of that.

The diff of two messages is computed with the `similar` crate, not with
`git`. The two texts are not in the object database, and writing them there
to diff them would break the rule that the tool writes nothing.

### 3.6 Reviewing a merge

A merge is reviewable, the way Gerrit reviews one. The default base is not a
parent. It is the **auto-merge**: the tree that git produces on its own from
the two parents. The diff against it is the work a person did, which is the
conflict resolution and nothing else.

Measured on a real merge between two release branches of a large C code
base:

| Base | Lines |
|---|---|
| Auto-merge (the default) | 8 406 |
| First parent | 140 774 |

The 140 774 lines are work that was already reviewed on the other branch. The
8 406 lines were never reviewed anywhere.

```sh
tree=$(git merge-tree --write-tree <parent1> <parent2> | head -1)
git diff-tree -p --no-color "$tree" <merge>
```

`git merge-tree --write-tree` needs git 2.38 or later. The first line of the
output is the tree. The lines after it describe the conflicts, and the exit
code is non-zero when there is one, which is normal here.

A merge is a change of the series like any other. Its bases sit in the base
selector, beside the patch sets, the way Gerrit puts them there:

| Base | What it shows |
|---|---|
| The auto-merge | The conflict resolution. The default |
| Parent 1 | Everything the merge brought in from the other side |
| Parent 2 | The same, from the other direction |

A **merge list** tab lists the commits that the merge brings in,
`git log --oneline <parent1>..<parent2>`. It is a list, not a review surface.

CAUTION: On git older than 2.38, `merge-tree --write-tree` does not exist and
there is no auto-merge base. The tool says so once, on standard error, and
falls back to the first parent, which is honest but long. It does **not** fall
back to `git diff-tree --cc`: a combined diff is a different format with no
single old line number, and an untested parser for it is worse than a base
selector the reader can see.

### 3.7 Blame

The diff can show who wrote each line of its left side, the way Gerrit
does. The **Blame** button and `b` turn the column on and off. The browser
keeps the choice (section 10.1).

The column reads the left side only, because that is the code the change
works on. The lines that the change adds are its own work, and a blame of
the right side would name the change on each of them.

| The left side | What the column shows |
|---|---|
| The parent, another version, or a parent of a merge | `git blame` of that commit, at the path of the left side |
| The auto-merge | Nothing. It is a tree, and a tree has no history |
| An added file, or the commit message | Nothing |

The server runs `git blame --incremental` and adds no option of its own.
So the configuration of the user applies, `blame.ignoreRevsFile` included,
and the column agrees with the terminal.

On a C code base with 240 000 commits, a file of 1 700 to 5 300 lines
costs 0.2 to 0.6 seconds. A long file that most commits touch costs much
more: a translation catalog of 39 000 lines and 7 400 commits takes 15
seconds. So the blame comes in two parts, and the interface asks for one
after the other:

| Part | What the server runs | What it answers |
|---|---|---|
| `recent` | `git blame --incremental <floor>..<left> -- <path>` | The lines that a commit above the floor wrote. 0.03 seconds on that catalog |
| whole | The same, then `git blame --incremental <commit> -- <path>` on each commit where the first blame stopped | Every line |

The floor is the commit under the series, the one that the boundary card
names. A line that the first blame leaves on a boundary commit names its
place in that commit, and the blame of that commit names who wrote it. So
the whole part answers what a plain `git blame` of the left side answers.
On the catalog, the two agree on all 39 000 lines. Every change of the
series shares the floor, so the long blame runs once per file for the run.
When the left side is not above the floor, the whole part is a plain blame
and the recent part is empty.

The lines of the series show at once, and they are the ones that open in
the review. If the whole part takes more than a second, the other lines
show `…` and the button reads **Loading blame…**, the way Gerrit says it.
A faster file shows neither, so nothing flickers from file to file. Gerrit
also shows a message at the bottom of the page. qreview does not: the
column stays on from file to file, and the message would come back each
time. Two requests for one blame share one `git`. A blame may run for 5
minutes, where any other call to git stops after 30 seconds.

Two other ways were measured on the catalog, and neither helps. A blame of
the lines on the screen alone (`-L`) still takes 4.5 seconds, because the
oldest line decides, and each context that the reader opens costs one more
call. The `--incremental` output, read as it comes, gives the lines on the
screen last.

The diff never waits for the blame: the interface asks for it after the
diff, and only while the column is on.

Each line shows the author date and the first name of the author. A line
that opens something is in full ink, and a line that opens nothing is
quieter, so the eye finds the links. Gerrit makes the rest of a run of one
commit quieter instead, and that read as noise. The tooltip heads the
commit the way `git log` does: the hash, the author and the date. The
whole message follows.

A click on a line goes to the commit that wrote it:

- If that commit is a change of the series, the change opens on the file,
  at that line, on the new side of its diff.
- Otherwise, if Gerrit holds that commit, its change opens on Gerrit, in a
  new tab. See section 6.5.
- Otherwise the click does nothing.

A line that opens something is a link, so the menu of the browser opens it
in a new tab. A change of the series has the address of section 8.2, which
names no line, so its new tab lands on the file.

### 3.8 A Markdown or AsciiDoc file, rendered

A Markdown or AsciiDoc file can be read rendered, in a pane beside its diff.
A file
always opens on its diff alone. A Show rendered button on the file asks the
server for the rendered page, and nothing else asks for it. A reader who
never presses it pays nothing. The pane stays open from one rendered file to
the next of the same change, until the reader hides it.

**The pane is for reading.** It shows the document, not the diff: the diff
beside it says what changed. No remark is written or shown in the pane. A
remark is written in the diff, as on any file.

**The margin says where the change is.** A file with several changes is
long to walk, so the pane marks in its margin the blocks that the diff of
the version read against the base read touches. The server reads that diff
with the `ps`, `base` and `ws` of the diff route. Then:

- If all the lines of a block are added, it carries `data-change="add"`, a
  green bar.
- If a block has some added lines, it carries `data-change="modify"`, an
  amber bar.
- A block owns the removed lines that it took the place of, and the ones
  that it lost between two of its own lines. It then carries
  `data-change="modify"` and the old lines, `data-old="40-42"`. A line that
  git rewrites is removed and then added, so it marks one block and adds
  no tick.
- Removed lines that no block owns become a red tick at that place, with
  the old lines in `data-old`. A click on the tick brings the diff to them.
  In a list the tick is an item, and in a table a row.

A bar, not a background: the pane must still read as the document. The old
text is not rendered. The bars and the ticks stand in one column at the
left of the page. The interface places each one at the height of its block,
so a nested item is marked in the same column as a paragraph.

**The pane and the diff follow each other.** When the pane opens, and each
time the diff scrolls, the pane brings to its top the first line of the new
side that the diff shows. A diff that fits on the screen never scrolls, so
the opening is what puts the pane on its hunk. When the reader scrolls the
pane, the diff brings under its bar the line at the top of the pane.

- The pane finds the block that holds the line. A blank line between two
  blocks counts for the next block.
- In a code block, the rows do not wrap, so each line of the source is one
  row, and the pane finds the row of the line.
- In any other block, the text wraps to the width of the pane, so a line of
  the source has no place of its own. The pane places the line by its share
  of the lines of the block, and reads a height back to a line the same way.
- A line that the diff folds has no row. The first line below the fold
  stands in for it.
- A scroll that one side makes to follow the other does not make the other
  side follow it back.

**The reader sets the width of the pane.** A bar between the diff and the
pane drags them wider or narrower, with the mouse or the arrow keys. The pane
can take almost all the room, to read the document. The diff keeps 120 pixels,
so it still has rows for the pane to follow. The browser keeps the width as a
share of the room, so it holds when the window changes. It starts at 44%.

**The diff wraps beside the pane.** While the pane is open, the diff wraps
its long lines, whatever `diff.wrap` says. The diff has about half the width
there. A table as wide as its longest line put the buttons of a gap under the
pane. When the pane closes, the diff follows `diff.wrap` again.

**Which files.** The language of the file decides, not its extension, so the
map of section 7 can make a house extension Markdown or AsciiDoc. The file
then carries `rendered: true`. A deleted file has no
new side, so it has no rendered page. A file of more than 1 MiB has none
either. The route then answers an error, and the pane says why.

**What is rendered.** The new side of the version read: the blob in the
target commit. The old side is read in the diff.

**The server renders.** It parses the blob with `pulldown-cmark` and the
GitHub extensions: tables, task lists, strikethrough, footnotes, alerts.
`syntect` colors a fenced code block in the language that its fence names,
so the classes are the ones of the diff. The page paints the HTML that comes
back. Nothing is cached: a Markdown file is small, and the marks depend on
the base.

An AsciiDoc file goes through `asciidoc-parser` and `asciidoc-html5`, in the
`secure` safe mode: an `include::` becomes a link, and nothing is read
beside the blob. `syntect` colors a source block in the language that it
names. The rest of this section holds for both languages, except where it
says otherwise.

**Each block knows its lines.** A leaf block carries `data-lines="12-18"`,
the lines of the source that it came from. A leaf block is a paragraph, a
heading, a code block, a table row, a thematic break, or the text of an item
in a tight list. A list, a quote and a table hold no lines of their own:
their children carry them. `pulldown-cmark` gives the byte range of each
block, and the server turns it into lines. This is what the pane follows the
diff by.

In AsciiDoc, the converter writes `data-source-line`, the first line of
each block, on its outer element, and the tree of the parser gives the last
line. A list or a table is one block: the converter anchors no item and no
row. A section gives its lines to its heading, and the header of the
document gives its lines to the title. A code block also carries
`data-code` on its `<pre>`, the line of its first row.

**Raw HTML is shown as text in Markdown.** The server writes every tag of
the page itself. HTML in the source comes out escaped, so a `<details>`
shows as the text `<details>`. A link to an `http`, `https` or `mailto` target opens in a
tab of its own. Any other link shows its target and opens nothing. The page
still passes the HTML through `DOMPurify`, as it does for a comment body.

**AsciiDoc HTML is cleaned on the server.** In AsciiDoc, raw HTML is part of
the language: a `++++` block, a `pass:[]` macro, an attribute value. The
server cleans the output of the converter with `ammonia`, from an allowlist:
no script, no style, no form, no media, no event handler. `data-lines`,
`data-change`, `data-old` and `data-code` are not on the list, so a file
cannot write them. A file can still write `data-source-line`, but the
server reads it only to find a block of the tree by its first line and its
kind: it can repeat the place of a block, and never remove a mark. Links
and images then follow the rules below, as in Markdown.

**The page draws a Mermaid diagram.** Mermaid draws in a browser only, so
here the server does not finish the page. It leaves a Mermaid block as a
code block with the class `md-mermaid`: a Markdown fence named `mermaid`,
an AsciiDoc `[mermaid]` or `[source,mermaid]` block. The page draws each
diagram in a frame of its own, with `sandbox="allow-scripts"` and a
Content-Security-Policy that lets no request out, and Mermaid runs with
`securityLevel: 'strict'`. The frame takes the place of the code and keeps
its lines. If Mermaid cannot read the diagram, the code stays, with the
error under it. The script of Mermaid is a chunk of its own, loaded only
for a file that holds a diagram. See `roadmap/stack.md`, 2026-11-06.

**An image comes from the object database.** The server resolves a relative
path against the directory of the file, and a leading slash against the top
of the tree. The page then reads the image from the tree of the version
read, through the blob route of section 8. That route answers only for an
image type, by extension, and for an image of 16 MiB or less. It sends every
image with `Content-Security-Policy: sandbox`, so an SVG opened on its own
runs nothing. An image on another host, or in a `data:` address, is not
fetched, because opening a review must not reach the network. It shows as
its alternative text and a link. A relative
link to another file shows its path and opens nothing, because that file is
not always part of the change.

### 3.9 An image, drawn

An image file of the change is drawn, so that the reader sees what changed.
The extension decides, as for the blob route: every image type, PNG, JPEG,
GIF, WebP, SVG and the others. The file then carries `preview: "image"`.

- An added image shows its new version. A deleted image shows its old
  version. A changed image shows the old and the new version side by side.
- Under each version, the page says its width and height in pixels and its
  size in bytes. An SVG with no width or height has its bytes only.
- **A binary image is drawn in place of its diff.** It has no diff, so
  nothing else takes the place. The file lists open its row.
- **An SVG is text for git, so its text diff stays the default.** A Show
  rendered button draws both versions in the pane of section 3.8. The pane
  does not follow the diff: a picture has no lines.

Both versions come from the object database, through the blob route. With
`side=old`, the route reads the left side of the diff: the base that `base`
names, as on the diff route. The old side of a rename is read at its old
path. The page fetches the bytes and draws them in an `<img>`, so an SVG runs
no script. An image over 16 MiB is not drawn: the route answers an error,
and the page shows it in the place of the picture.

A remark on an image is a remark on the file. A remark on a region of the
image, and modes to compare two versions, can come later.

### 3.10 An HTML page, drawn

An HTML file, `.html` or `.htm`, carries `preview: "page"`. Its text diff
stays the default. A Show rendered button draws the new side of the version
read in the pane of section 3.8. A deleted page has no new side, so it has
no button.

**The page runs nothing and reaches nothing.** The pane holds a frame with
`sandbox` and no permission: no script, and an origin of its own. The blob
route sends the page with a Content-Security-Policy that loads only the
inline styles, and images and fonts in `data:` addresses. So a style, an
image or a font in another file does not load, and neither does anything on
another host. A warning above the frame says so, because the page can look
different in a browser.

The pane does not follow the diff: a page has no blocks that know their
lines.

## 4. Data model

The types below are the contract between the two sides. The Rust structs in
`model.rs` are the source. The TypeScript below is what the interface reads.

```ts
type Series = {
  repo: RepoInfo;
  head: string;            // commit hash of the newest change
  oldest: string;          // commit hash of the oldest change loaded
  changes: ChangeSummary[];
  boundary: Boundary;      // why the walk stopped
};

type RepoInfo = {
  root: string;            // the top level directory
  remote: string | null;   // the canonical remote URL, when there is one
  id: string;              // what the comment store is keyed by
  name: string;            // what to call it: the project, or the directory
};

type Boundary = {
  kind: 'merge' | 'tag' | 'base' | 'guess' | 'root';
  commit: string;          // the commit under the boundary, not loaded yet
  subject: string | null;  // its subject, so the card says what comes next
  remaining: number | null;// commits left to the base, on a short batch
  reason: string;          // shown on the card, for example "on origin/rel-3.0"
  guessed: boolean;        // true when a guess produced this stop
  merge?: {
    subject: string;
    parents: { commit: string; refs: string[]; remote: boolean }[];
  };
};

type ChangeSummary = {
  key: string;             // Change-Id, or "sha-<hash>"
  changeId: string | null;
  subject: string;
  author: string;
  commit: string;          // the local commit hash
  parents: string[];       // the parents of the commit, in order
  patchSetCount: number;
  commentCount: number;
  unresolvedCount: number;
  isMerge: boolean;
  lines: { added: number; removed: number } | null; // against the first parent, null on a merge
  own: boolean;            // false on the change of a colleague, section 5.9
};

type PatchSet = {
  number: number;          // 1 based, the local commit is the highest
  commit: string;
  parent: string;
  origin: 'local' | 'prev' | 'gerrit';
  createdAt: string;       // ISO 8601
  gerritRef?: string;      // refs/changes/NN/CCCC/P
  posted: number;          // the threads Gerrit holds on this version, 0 when it has none
  unresolved?: number;     // those that wait. Absent over ssh, which gives no state
};

type FileDiff = {
  path: string;
  oldPath: string | null;  // set on a rename or a copy
  status: 'added' | 'modified' | 'deleted' | 'renamed' | 'copied';
  language: string;        // the syntect language name
  binary: boolean;
  added: number;
  removed: number;
  oldMode?: string;        // `100644`, `100755`… Both set only when the mode changes
  newMode?: string;
  preview?: 'image' | 'page'; // the browser can draw the file. See sections 3.9 and 3.10
  hunks: Hunk[];
  rendered?: true;         // the file can be read rendered. See section 3.8
};

type Hunk = {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  header: string;
  rows: Row[];
};

type Row = {
  kind: 'context' | 'add' | 'remove';
  oldLine: number | null;
  newLine: number | null;
  text: string;
  tokens: Span[];          // syntax classes, from syntect
  words?: WordSpan[];      // intra-line marks, absent on a context row
  rebase?: boolean;        // the rebase brought the row, see section 3.3
  trailing?: number;       // where the whitespace at the end of an added line starts
};

type Span = {
  start: number;           // a byte offset into text
  end: number;
  cls: string;             // a CSS class, for example "src keyword control"
};

type Blame = {
  commits: BlameCommit[];  // each commit once, in the order its first line
                           //   comes. Empty when the left side has no history
};

type BlameCommit = {
  commit: string;
  author: string;
  email: string;
  date: string;            // the author date, ISO 8601 in UTC
  message: string;         // the whole message
  path: string;            // the path of the file in that commit
  ranges: {
    start: number;         // the first line, on the left side of the diff
    end: number;           // the last line, included
    origin: number;        // the line of start in that commit
  }[];
};

type Rendered = {
  html: string;            // leaf blocks carry data-lines, and data-change
                           // when the diff touches them. See section 3.8
};
```

## 5. Comment storage

### 5.1 Layout

```
$XDG_STATE_HOME/qreview/           (default ~/.local/state/qreview)
  repos/
    <repo-id>/
      repo.json                    remote URL, last known path, tool version
      server-<worktree-id>.json    where the server of a worktree listens (section 11)
      lock                         held for each read and write of a change file
      changes/
        I8f3a...c21.json           one file per change
        sha-4a91...f0.json
      commits/
        4a91...f0.json             one file per commit that has a declared link
```

`<repo-id>` is the first 16 hexadecimal characters of the SHA-256 of the
canonical remote URL. The canonical form drops the user, the port, and a
trailing `.git`, so `ssh://review.example.com:29418/myproject` and
`review.example.com:myproject.git` are the same repository. A repository with no remote falls back to the hash of the
real path of the top level directory.

One file per change keeps a write small and a manual repair possible. A
comment route is scoped under its change for the same reason: one file is
read, and one file is written.

### 5.2 The file of a change

```json
{
  "version": 6,
  "key": "I8f3a...c21",
  "subject": "net: fix the retry loop",
  "reviewed": false,
  "comments": [
    {
      "id": "c-01H...",
      "patchSet": 2,
      "commit": "af448g15...",
      "createdAt": "2026-08-20T14:02:11Z",
      "updatedAt": "2026-08-20T14:02:11Z",
      "scope": "line",
      "body": "This loop retries forever when the socket is closed.",
      "anchor": {
        "file": "src/net.blk",
        "side": "new",
        "startLine": 42,
        "endLine": 42,
        "blob": "b7a1...",
        "lineHash": "sha256:9c1f...",
        "context": ["    for (;;) {", "        rc = read(fd);", "..."]
      },
      "author": "reader",
      "done": false
    },
    {
      "id": "c-01J...",
      "parent": "c-01H...",
      "author": "agent",
      "patchSet": 2,
      "commit": "af448g15...",
      "createdAt": "2026-08-20T14:05:40Z",
      "updatedAt": "2026-08-20T14:05:40Z",
      "scope": "line",
      "body": "Should a closed socket end the loop, or retry the connect?",
      "blocked": true
    },
    {
      "id": "c-01K...",
      "parent": "gerrit:a3f1c0de_7b2e9a41",
      "author": "agent",
      "agentName": "Claude",
      "patchSet": 2,
      "commit": "af448g15...",
      "createdAt": "2026-08-20T15:10:02Z",
      "updatedAt": "2026-08-20T15:10:02Z",
      "scope": "line",
      "body": "Done. A closed socket now ends the loop.",
      "gerrit": {
        "state": "sent",
        "patchSet": 2,
        "resolve": true,
        "id": "5e0d2b17_c4a8f3e2",
        "sentAt": "2026-08-20T15:12:40Z"
      }
    }
  ]
}
```

Format 4 added `author`, `parent`, `done` and `blocked`, and `moves`, the
earlier places of a remark that `qreview migrate` moved (section 5.6). Each
one carries a default, so a file of format 3 reads as a set of remarks by
the reader, each alone in its thread, none of them done, none of them moved.

Format 5 added `gerrit`, the remarks bound for Gerrit (section 5.8), and a
`parent` that names a thread of Gerrit as `gerrit:<id>` (section 6.8). A
comment with no `gerrit` stays in qreview, so a file of format 4 reads as
it did.

Format 6 added `deleted`: the comments that Delete and Clean took away,
oldest first. A comment is never erased from the disk, for a study of the
reviews and for a restore by hand. Nothing reads `deleted`: not the page,
not the export, not a count. Each entry holds the comment as it stood, and
how it went:

```json
"deleted": [
  {
    "deletedAt": "2026-08-21T09:12:03Z",
    "deletedBy": "reader",
    "how": "clean",
    "comment": { "id": "c-01H...", "...": "..." }
  }
]
```

`how` is `delete` or `clean`. To restore a comment, stop the server and move
its `comment` back into `comments`, with its replies. A file with no
deleted comment omits the field, and a file of format 5 reads as one with
none.

The versions of a change are not stored. They are read from git, and the
`commit` of each comment says which one a remark was written against. See
section 5.4.

`scope` is `line`, `range`, `file`, or `change`. A `file` comment has an anchor
with no line. A `change` comment has no anchor.

Nothing writes a `change` comment any more. The convention is to write a
remark about the whole change on the commit message, which is a file like any
other. That is what a session already reads, and what the export already
lists first. The ones a `change` scope left behind are still read, and shown
on the commit message with the rest. So are the remarks Gerrit holds about
the whole change, section 6.3.

A `range` covers `startLine` to `endLine`. It can also open and close inside a
line: `startChar` and `endChar` then hold the first character on the first
line and the one after the last on the last line. Both count **UTF-16 code
units**, the units the browser measures a selection in, and the units every
offset that crosses the wire already uses. A range with no characters covers
whole lines.

A comment can open a thread. The reader is one author; an agent that works
on the same series in a terminal is the other. Both write remarks, both
reply, and either one closes a thread with Done. See section 5.5.

What a reader has typed and not saved is not a comment, and it never reaches
the store or the export. The browser keeps it under `qreview.drafts` in its
own storage, keyed by the change, the file and the line, and the box opens
again on it when the reader comes back to that file. Saving or cancelling
drops it.

A draft is a comment like any other, with `"draft": true`. Nothing publishes
it anywhere, so a draft is only a mark that the author has not finished.

### 5.3 Anchoring across patch sets

A comment is written against one patch set. The reader who opens another patch
set must still see it.

```
1. The blob of the file is the same       -> the same line, done.
2. Look for lines with the same lineHash  -> score each candidate on the
   context lines, keep the best score above the threshold.
3. No candidate                           -> the comment is unanchored.
```

The three branches read the tree the `side` of the anchor names: `new` reads
the patch set, `old` reads what it is diffed against. Every line of the left
column takes a remark, deleted or not, and it is anchored on the base. A
rebase that moves that line moves the remark with it.

A range is anchored by its first line, and keeps its length: the last line
follows the first by however many lines it stood below it. The characters
are kept as they were written. Anchoring reads lines, and a line that moved
is still the same line.

An unanchored comment is never dropped and never moved in silence. The
interface lists it in a panel beside the file, with the patch set it was
written against and the text of the line it pointed to.

### 5.4 The second round

You review, an agent corrects the code and amends the commits, you review
again. The remarks of the first round are all still there, and every one of
them is one you have already dealt with.

Each comment records the commit it was written against. Two things follow.

**The version that was reviewed is found on its own.** A commit that carries
a remark and is not the one under review is offered as a patch set, without
`--prev`. The diff between the two is what the correction did.

**A remark names the version it was written on, and that is the only word on
whether it still counts.** A remark written on the sha the change carries now
is a **current** one. Any other is a **previous** one: the round it belongs to
is over. Nothing guesses whether the work was done; the sha is a fact, and the
tool says no more than it knows.

A version that is not the newest is history. Its remarks are shown and cannot
be edited there: the newest version is where a review is written.

**A previous remark is shown, and counted nowhere.** The export, the counts
on the series, on the files and on the copy buttons all hold the current
remarks and no others: a round that is over must not be handed to an agent
again, or it does work that is done.

A thread of Gerrit follows another rule. Gerrit says whether it is
resolved, so qreview reads that fact and guesses nothing. An unresolved
thread counts on whatever patch set it was posted, the way Gerrit counts
it. Section 6.8 holds the rules. When REST does not answer, qreview does
not know the state of a thread, and counts none of them.

**The diff shows the remarks of the version on the screen, and no others.** A
remark of another version speaks of code that is not there. Open the patch set
it was written on and it is on its line, grey rather than the draft yellow,
tagged `previous`, naming the patch set and the sha. Nothing is hidden: the
pane lists every remark of the change, under the version each one belongs to.

Two versions read one against the other are both on the screen. A remark of
the version on the left stands in the left column, on its own line, the way
section 6.3 places a remark of Gerrit. A remark on a removed line of that
version speaks of its parent, which no column shows, so the diff leaves it
out.

**A previous remark is read, and never written on.** It has no Edit and no
Delete: the round it belongs to is over, and a record that can be rewritten is
not a record. A version that is not the newest takes no new remark either: one
written there would be anchored on the newest version, at the line numbers of
the one on the screen.

**A change with no `Change-Id` finds its earlier versions in the reflog**,
when no link of section 5.6 names them.
The `Change-Id` is what keeps a review under one key across an amend. Without
one the key follows the sha, so the round before sits under the key of a
commit nothing points at. Git has not lost that commit: an amend stops
pointing at it, and the reflog keeps the pointer.

A commit of the reflog is an earlier version of a change when it carries the
same subject, when the series cannot reach it — a commit of the history that
shares a subject is left alone — and when that subject names exactly one
change of the series. It becomes a patch set, and its remarks are read as
remarks of that change.

Nothing is moved. The store keeps every file where it is, and a link that is
wrong costs a patch set in a list and a read-only remark from a round that is
over. A change that carries a `Change-Id` is left out of this: its identity is
in its message, and guessing beside that is only a way to be wrong.

**A change opens on its newest version, always.** The number of a patch set
means nothing across changes: patch set 4 of one is not the work of patch set
4 of another, and a reader who opened an old version of one change did not ask
for an old version of the next.

**A remark whose line the version has lost falls back rather than gives up.**
The file it was written on is the nearest true place, and when the change no
longer touches that file, the commit message is.

Everything that belongs to no line of the file stands **before the first
line**, inside the code, the way Gerrit puts a remark about a file above line
1. A band above the diff took the top of every screen, on every file, whether
it held anything or not.

### 5.5 Threads and the agent

An agent, such as a Claude Code session, works on the series in a terminal: one of its own, or the pane of the page that qreview starts it in (section 1.1). It writes remarks, answers the ones of the reader, and amends the commits itself. qreview never calls a network service for it: it reads what the agent commits, and it stores what the agent writes through the commands of section 11. An agent in a terminal of its own can also start qreview.

**The agent works on the version that the page shows.** The worktree of the agent is not the series under review: with `qreview <gerrit-url>` it is another branch, and on the series of `HEAD` the reader may read a commit under the top. So the page names the change it shows, the commit of the version on the screen, and the base it is compared with, at each move of the reader (`PUT /api/view`, section 8). The server keeps the newest one, in memory, for all the pages. `qreview target` prints it, with the series and the `HEAD` of the worktree. The procedure that `qreview skill` prints tells the agent that "this commit" is that version, that it reads its files with `git show <sha>:<path>` and never from the disk, and that the findings of another skill, such as a review, are remarks to write with `qreview comment`, not code to change.

**A thread is a remark and its replies.** A reply names its remark in
`parent`, and only a remark that opens a thread is a parent: a reply to a
reply is a reply to the thread. A reply carries no anchor and no scope of
its own; it stands where its thread stands. Its `commit` is the version the
change carried when it was written. The round a thread belongs to is the
`commit` of its remark, and section 5.4 reads that one only. A thread of
Gerrit can take replies in qreview too, by the rules of section 6.8.

**`author` is `reader` or `agent`.** The commands of section 11 send
`"author": "agent"`; the interface sends no author, and a write without one
is the reader's. Both hold the same session token, so this is a label and
not a permission. The interface draws the writing of the agent in a style of
its own.

**`agentName` is the name that the agent gives itself**, on a comment of the
agent only. The agent gives it with `qreview wait --agent <name>`, and the
server keeps the newest one in memory. Each wait sends it, so a server that
restarts learns it at the next wait. The server writes it on each comment of
the agent; a body that carries one is ignored. A draft of Gerrit starts with
it (section 6.7). Format 6 added it.

**`done` is on the remark that opens the thread**, the way Gerrit has a
Done box on a thread. The agent or the reader checks it. A done thread is
grey and folded, and one click on its header folds or unfolds it without a
change of state. Clearing the box opens the thread again, and so does a new
reply of the reader.

**A done thread is counted nowhere and left out of the export.** The work is
done; the agent must not get it again. It is still on its line, and it is
never deleted by qreview on its own.

**`blocked` is on a reply of the agent.** It says that the agent needs the
reader before it can change the code: it asked a question, or it met a
problem it cannot solve alone. A thread is blocked while its last reply is a
blocked one, so the next reply of the reader ends it, with no flag to clear.

A blocked thread asks for the reader:

- it opens unfolded, in a strong color;
- its change in the series and its file in the file list carry a mark;
- the title of the browser tab starts with the number of blocked threads, so
  the reader sees it from another window.

**The agent answers when the reader asks, and not before.** Every write of
the reader reaches the page at once, but `qreview wait` returns on a
request alone: **Ask agent** on a thread, or **Save and ask** in a box.
Ctrl+Shift+Enter asks too: in a box it saves first, and on a line it asks
about the thread under the cursor. The request names one thread. The reader writes,
changes and deletes remarks in peace, and a remark costs the agent nothing
until it is asked about.

**A previous thread is read, and never written on**, the rule of section
5.4. It takes no reply and no change of `done`. A remark staged for Gerrit is the exception: it stays on its patch set after an amend, and its thread takes a reply, because the newest reply is the text that goes out (section 5.8).

**A word that the agent answered is read, and never rewritten.** A remark
or a reply of the reader has no Edit once an answer of the agent stands
under it. The answer speaks of the words as they stood. Such a reply has no
Delete either, or its answer would speak of nothing. The interface holds
this rule, and the server does not: `author` is a label.

**Deleting a remark deletes its thread.** A reply deleted alone leaves the
thread as it was. The remark keeps its Delete after an answer, because the
answers go with it. A deleted comment leaves `comments` for `deleted`, in
the same file (section 5.2).

### 5.6 New versions, declared

An agent that amends a commit knows which commit the new one replaces. It
says so, and qreview stops guessing:

```
qreview migrate --from <old sha> [--to <new sha>] [--done <id>,...] [--blocked <id>=<text>]...
```

**The link belongs to the commits.** `migrate` writes one small file per
commit under `commits/`:

```json
{ "previousVersion": "4a91...", "nextVersion": null, "declaredAt": "2026-10-03T14:02:11Z" }
```

The old commit gets `nextVersion`, the new one `previousVersion`. The
versions of a change are the chain these links make, walked back from the
commit under review. Each one is a patch set, and its remarks are read as
remarks of the change, whatever key they were written under. A change needs
no `Change-Id` for this. The reflog guess of section 5.4 stays for an amend
that nobody declared.

**A version is never dropped, as on Gerrit.** One commit has one next
version. If the old commit already has one, the new commit follows the last
version of that chain, the way Gerrit adds a patch set after the last one.
This happens when the reader drops an amend and amends the old commit again:
the dropped commit stays a patch set between the two. The threads of the
last version move to the new one, and so do the threads written on the old
commit since. The answer of `migrate` names that last version in `after`.

`migrate` refuses, and changes nothing, when both commits carry a
`Change-Id` and the two differ. When one is present it is a check, never a
requirement. The last version of the chain is checked the same way.

**The threads move with the declaration.** Every thread of the old version,
open and done, moves to the key of the new commit: its `Change-Id`, or
`sha-<new>`. A remark gets the new `commit` and the new anchor, and its
earlier place goes onto `moves`:

```json
"moves": [{ "commit": "4a91...", "anchor": { ... }, "movedAt": "..." }]
```

So the move is explicit, stored, and readable afterwards: the rule that a
comment is never moved in silence holds. A done thread moves too, grey and
folded, until the reader cleans it. Older rounds stay on their own version.

**The old version keeps its record.** A thread that moved is stored once,
on its new version. Read on a version it left, it stands there again: at
its place in `moves`, with the replies written on that version, read only,
and a tag that says where it went and leads there. The comments route
builds these copies for the versions on the screen; each takes the id
`<id>@<sha>`, and `moved` in the answer maps it to the thread and the
version it went to. Nothing stores them, counts them, or exports them.

The new key is written before the old one is emptied. A write that fails
between the two leaves a thread in both places, never in neither.

**The new line of a remark** comes from the first of these that gives one:

1. A line map built from `git diff <old> <new> -- <file>`, `-M` on, run as a
   child process so it follows `diff.algorithm`. A line outside the hunks
   moves by the offset of the hunks above it. A line inside a hunk was
   changed by the new version, and goes to the first line of the new text of
   that hunk, or to the line before the hunk when the hunk only removes.
2. The fallback of section 5.4: the file, then the commit message.

A remark on the old side reads the parents of the two commits instead. A
range keeps its length, as in section 5.3.

`--done` and `--blocked` reply as the agent, on the new version, after the
move. One command, so the reader never sees the threads half moved.

**The unsaved remarks move too.** The browser keeps what the reader typed
and did not save (section 10.1), and the server never sees it, so a migrate
cannot move it. The `migrated` event names both versions and the key the old
one was kept under; the page asks `POST /api/map` where each of its places
landed, by the same line map, and moves each draft there. A draft whose file
the new version deleted goes to the commit message, with a first line that
says where it was typed. The drafts of a reply or an edit are kept under the
id of their thread, which a move does not change, so they need nothing.

### 5.7 Fix and Clean

**Fix this change** asks the agent to correct the change on the screen. A
button, and `a` outside a text field, the key that opens the reply dialog
in Gerrit. **Fix the series** asks the same for every change of the series,
with `A`.

- It opens a dialog that lists the open threads the agent will deal with:
  the place and the first line of each. On the series, the subject of each
  change heads its threads. `Enter` sends, `Escape` closes, and no other
  key does anything. A key typed by mistake opens the dialog and sends
  nothing.
- If a thread of the change, or of the series, waits for the reader, the
  dialog lists those threads instead and sends nothing. `Enter` jumps to
  the first one.
- Without an agent, the buttons are disabled, and `a` and `A` open
  nothing. The server knows an agent listens while a `qreview wait` is
  open, or ended shortly before (section 8.3), or while a fix runs, and
  says so on every answer of `/api/events`.
- Sending writes a `fix` event, author the reader, naming the change.
  `POST /api/series/fix` writes one with an empty key, for every change of
  the series. `qreview wait` returns it like any other.

**A fix runs until the agent waits again.** The agent works with no wait
open, for minutes, so the end of its work is the next wait it opens. The
server then writes an `idle` event, once, when the agent wrote since its
last wait. Until then every answer of `/api/events` carries `"working":
true`, and the agent counts as listening, for 30 minutes at most: past
that, it is taken for gone.

While the agent works, the page holds what the agent writes: it notes which
change to read again, and whether a migrate asks for the whole series, and
reads nothing. It says **Agent working…** beside the disabled Fix
buttons. When the work ends, it moves the drafts (section 5.6) and reads
once. A fix longer than ten minutes is shown once every ten minutes, and
held again, so a long fix shows where it stands without a reload at each
step. A page opened during a fix learns of it from the first answer of
`/api/events`.

**A reader who looks elsewhere is told.** When a fix ends, or the agent
answers outside one, and the page does not have the focus, the page shows
a notification of the browser: the fix is done, or the agent answered, and
how many questions wait. The browser asks for leave on the first Fix or
Ask, the clicks that start work for the agent, and its answer is the only
setting.

**The tab title says whose turn it is.** It starts with ⏳ while the agent
works on a fix or on a question asked, and with ◑◒◐◓, turning once a
second, once the agent is done and until the page has the focus again.
While a question of the agent waits, the turn stays the reader's whatever
the focus: looking at the page answers nothing. A tab among many, or a
notification refused, still says it.

**Clean** deletes every done thread of the change on the screen. A
thread reopened since is not done, and stays. The browser waits three
seconds with an Undo before it asks the server, because the page brings
no deleted thread back. The file keeps it under `deleted` (section 5.2).

### 5.8 Remarks for Gerrit

A remark stays in qreview unless somebody marks it for Gerrit. A marked remark carries `gerrit`, and its `state` says where it is:

| `state` | Meaning |
|---|---|
| `staged` | It waits for the reader to click Send |
| `sent` | It is a draft on Gerrit, under the account of the reader |

**Who marks a remark.** The reader checks **For Gerrit** in the box, or on a remark of their own. The agent writes a staged remark with `qreview comment --gerrit` or `qreview stage` (section 11). Only the reader sends, with a click on Send. The send route refuses a request that comes on the Unix socket. Without an authorization, the agent carries the drafts that the reader sent to Gerrit, and only those (section 6.10). This is a convention and not a lock, because the agent holds the session token. The draft is the lock: a remark sent by mistake reaches nobody until the reader publishes it in Gerrit.

**What goes out is the last word of the thread, and nothing else.** That is the newest reply, or the body of the remark when it has no reply. The reader often asks the agent to word the remark, and the answer is the text for the colleague. The older replies stay in qreview, so the rest of the conversation with the agent never reaches the colleague. The page tags the reply that goes out. A reply to a thread of Gerrit goes out as a reply in that thread, by the rules of section 6.8.

The usual path, when the reader wants the agent to word a remark:

1. The reader writes a remark and asks the agent about it.
2. The agent answers, and the two talk in the thread.
3. The reader asks the agent to put the remark on Gerrit.
4. The agent runs `qreview stage <id>`. This stages the thread, and writes the text for the colleague as its newest reply. One thread is one remark on Gerrit.
5. The reader reads it, edits it if needed, and clicks Send.

A reply of the agent after that would become the text. So the agent writes no other reply in a staged thread, and runs `stage` again when the text changes.

**A remark goes to the patch set it was written on.** Its `commit` must be the revision of a patch set that Gerrit holds, and `gerrit.patchSet` names that patch set. On a version that is **Local** (section 6.1), For Gerrit is disabled, and says to push the version first.

**A staged or sent remark stays on its version.** `qreview migrate` (section 5.6) moves every other thread, and leaves these. A draft belongs to a patch set of Gerrit, and the new local version is not one yet.

**The reader edits a staged remark, whoever wrote it.** It goes out under the name of the reader. Clearing For Gerrit makes it a plain remark again, with its author unchanged.

**A staged remark is not work for the agent.** It is a message to a colleague: it is not in the export, and Fix does not count it. The Send button counts it.

**Send** is a button on the change, and one on the series. It opens a dialog that lists each staged remark: the place, the first line, and the patch set. `Enter` sends, and `Escape` closes, as in the dialog of Fix (section 5.7). Each remark becomes one draft (section 6.7). A remark that Gerrit refused stays staged, and the dialog names the error. The others are sent: one failure does not hold back the rest.

**A sent remark is read only in qreview.** The draft lives in Gerrit now, and the reader edits or publishes it there. The remark carries a tag, **Draft on Gerrit**, that links to the change. qreview reads the drafts and the comments of the change again at each read of the change, and then:

| Gerrit holds the `id` as | What qreview shows |
|---|---|
| A draft | The remark, tagged Draft on Gerrit |
| A published comment | The thread of Gerrit, in place of the remark |
| Neither | The remark, tagged **Deleted on Gerrit**, which the reader can stage again. Without an authorization, nobody knows: the tag stays Draft on Gerrit |

A comment is never lost: the local remark stays in the store in each case.

**Send** shows only when a remark is staged, so a review that sends nothing looks as it always did. Without an authorization (section 6.6), an agent that listens sends in place of REST (section 6.10). With no such agent either, Send says why. For Gerrit still works then: the reader stages now, and sets `gerrit.auth.command` or starts the agent before the send.

### 5.9 A change of a colleague

A change is the reader's own when the committer email of its commit equals `git config user.email`. Any other change is the change of a colleague. A rebase or an amend makes the reader the committer and keeps the author, so a series that the reader took over is the reader's own. A change fetched from Gerrit keeps the uploader as committer. On the change of a colleague:

- **Fix this change**, **Fix the series** and the export work as on a change of the reader. The reader decides whether to amend the change or to send remarks to Gerrit: a reader who takes over the series of a colleague amends it.
- The export also holds the remarks staged for Gerrit and not sent: the agent helps word them.

For Gerrit starts clear in every box, as on a change of the reader: the reader decides what goes to Gerrit. The agent stages without a request on such a change, though. A remark of the reader on the change of a colleague is meant for its author, so when the agent answers it with a remark for the author, it stages that remark (`qreview stage`). Its own remarks on such a change are staged too: `qreview comment` stages them without `--gerrit`, and writes a plain remark where Gerrit does not hold the version. Nothing leaves before the reader clicks Send.

Without `user.email`, every change is the reader's own.

## 6. Gerrit integration

### 6.1 Reading the coordinates

| Item | Source |
|---|---|
| Host and port | The `origin` remote URL. `ssh://review.example.com:29418/myproject` gives the host and 29418 |
| Project | The path of the remote URL, without a trailing `.git` |
| Branch | `git show <rev>:.gerrit-branch` when that file exists in the commit, then the configuration, then the upstream branch name |
| Change-Id | The commit trailer |

The list of versions is ordered the way they were written, and the commit
under review is last whatever the dates say: it is what a reader opens on.
Gerrit owns the numbering of the versions it knows, because those numbers are
what a reviewer on the server sees. A version Gerrit never saw is not a patch
set of the change and takes no number of one: the interface calls it **local**.

Each version says where it is, because the two facts are separate. The name
says whether the server knows it: `Patch set 3`, or `Local`. The mark after
the date says when the commit is not in this clone: `· not fetched`, and a
version that is here carries nothing. A mark that reads the same on every
version says nothing at all, and an amended-away version is often still in the
object database, so `here` was on most of them.

### 6.2 The query

```sh
ssh -p 29418 review.example.com gerrit query --format=JSON --patch-sets \
    --comments "change:I8f3a...c21 project:myproject branch:rel-3.0"
```

The answer gives the change number and one entry per patch set, with the ref
and the remarks already posted on it. Then, for each patch set the user opens:

```sh
git fetch origin refs/changes/21/12321/1
```

The fetch is lazy. The query alone lists the patch sets. Nothing is downloaded
before the user selects one.

### 6.3 The remarks already posted

`--comments` adds to the query what reviewers have already written on each
version. qreview shows them, read only, beside your own.

This section is the reading over ssh. When the REST API answers (section
6.6), section 6.8 reads the same remarks with their ids and their state,
and replaces this reading. qreview never votes, in either case.

A server that does not know an option answers nothing at all, and the patch
sets would go with the remarks. So a query the server *refused* is asked again
without `--comments`. One that was never answered is not: nothing came back
the first time, and the reader is already waiting.

The ssh answer gives a file, a line, an author and a text, and nothing else:

| Missing | What qreview does |
|---|---|
| An id | Makes one from the patch set and the place |
| A side | Reads every line as a line of the version it was posted on |
| A reply link | Two remarks on one line are a thread, in the order given |
| A timestamp | Shows the patch set instead |

The change info says that the remarks came over ssh, and that
`gerrit.auth.command` lets qreview read them over REST, with their side, their
range and their state.

A remark shows on the version it was posted on and nowhere else, the way
Gerrit shows it:

| The remark was posted on | Where it shows |
|---|---|
| The version on the right | The right column, on its line |
| The patch set on the left | The left column, on its line |
| Neither | Not in this diff |

So over ssh, a reader of a newer version sees none of the remarks of an older
one. Each patch set carries the count of its remarks. If an older version holds
remarks and the version on the right holds none, the patch set bar names that
version. It offers to read the right one against it. With REST, an older
version holds that way only its resolved threads, because section 6.8 carries
the others to the right.

A remark of another version speaks of code that is not on the screen, the
rule of section 5.4. It is anchored on its own version by the rules of
section 5.3. A version that was never fetched holds no line to hash, so its
remarks are unplaced, and they stand at the top of their file.

Read over REST, a remark with `side: PARENT` speaks of the parent of its patch set. It shows in the left column when that patch set is read against its parent, and nowhere else.

Gerrit shows the commit message as `/COMMIT_MSG` under a header that qreview
drops. The header has one line per parent, four lines for the author, the
committer and their dates, and a blank line. So a remark on the message moves
up by that many lines. A remark on the header itself is about the whole
message. So is a remark on a version that is not in the clone, because its
parents cannot be counted.

Gerrit 3 files a remark about the whole change, the one its Reply box writes,
under the path `/PATCHSET_LEVEL`, with no line. No change holds that path, so
qreview shows the remark on the commit message, above its first line, where
a remark of its own about the change stands.

### 6.4 Failure

Gerrit is optional at every point. A query that fails, times out, or finds
nothing produces a warning line in the interface and leaves the local review
working. The default timeout is 5 seconds. `--no-gerrit` skips the query.

A series is asked about in queries of 10 changes at most, 4 of them at a
time. Each change costs the server time, its remarks most of all: on one
server, 48 changes in one query ran past the timeout, and every change of
the series read as never pushed. A query that times out answers no for its
own changes only, for the rest of the run.

### 6.5 The commits of a blame

A line of the blame opens its change on Gerrit when the server holds its
commit (section 3.7). The interface asks the server about the commits of
the lines on the screen that the series does not hold, in one query:

```sh
ssh -p 29418 review.example.com gerrit query --format=JSON --patch-sets \
    "(commit:4a91...f0 OR commit:77f2...9a) project:myproject"
```

A commit is held when a patch set of a change carries it. The link is the
`url` of that change. A server with no web address gives no `url`, and
then the line opens nothing.

Gerrit is asked, and never guessed. A link built from the `Change-Id`
alone would open an empty search for a commit that was never pushed.

The interface asks after the blame is on the screen, so the column never
waits for the round trip. A line becomes a link when the answer comes. A
context that the reader opens asks about its new commits. The answers are
kept for the run, the ones that found nothing included, and a refresh
forgets them.

Only the lines on the screen are asked about. The blame of a long file
names thousands of commits, and each commit of a query costs the server
time: on one server, a query of 5 commits took a second where 1 took 12
ms. So one query carries at most 25 commits, and it may run for 30
seconds, where the other queries stop after 5. Nobody waits for it: the
column is already on the screen. A query that does not answer in time
says nothing about its commits, so nothing is kept, and the next request
that names them asks again. The queries of one file do not wait for the
queries of another.

A `change:` query is no faster. On the same server, one `Change-Id` took
18 seconds.

### 6.6 The REST API and its authorization

The ssh query gives no comment id, no thread link and no resolved state, and ssh cannot write a draft. Sections 5.8 and 6.8 need all four, so they use the REST API of Gerrit. Everything else stays on ssh: the query, the patch sets, the fetch and the commits of a blame.

**The address.** The ssh query gives the `url` of a change, such as `https://review.example.com/c/myproject/+/12321`. The address of the API is what comes before `/c/`, or before the number in the older form `https://review.example.com/12321`. `gerrit.url` in the configuration (section 10) sets it when the server gives no `url`. An address that is not `https` is refused: the authorization would cross the network in clear.

**The authorization.** The ssh key does not open REST. Each call goes to a route under `/a/`, with an `Authorization` header. qreview holds no secret, and knows no login method. A command of the reader gives the header: `gerrit.auth.command` in the configuration of the user (section 10), a program and its arguments, run with no shell.

```json
"gerrit": { "auth": { "command": ["gerrit-auth", "--profile", "work"] } }
```

The command prints one JSON object:

```json
{ "authorization": "Bearer eyJhbGciOi...", "expiresIn": 3600 }
```

| Field | Meaning |
|---|---|
| `authorization` | The value of the header: `Bearer <token>` for a token of OIDC, `Basic <base64 of user:password>` for an HTTP password of Gerrit |
| `expiresIn` | Optional. The seconds that the value lasts. Without it, the value lasts for the run |

The organization supplies the command, and names it in the configuration of the site (section 10), so that it reaches every reader at once. It can run a flow of OIDC with a refresh token, or ask a central service. `examples/gerrit-auth-basic.sh` asks the user name and the HTTP password of Gerrit in the terminal.

**When it runs.** At the first REST call of the run, and not before: a series with no Gerrit asks nothing. The reader runs `qreview` in a terminal, so the command gets that terminal, and `QREVIEW_INTERACTIVE=1`. It may ask a user name and a password there, or open a browser for OIDC, and it has 5 minutes. Meanwhile the chip of the slow calls says that the server waits for a login in the terminal (section 11). With no terminal, the command gets no standard input and 15 seconds: it answers from what it keeps, or fails, and the page shows the first line of its error output. In both cases `QREVIEW_GERRIT_URL` holds the address of the API. The standard output of the command never reaches a message: it holds the secret.

**Only the site or the user names the command.** A `.qreview.json` that sets `gerrit.auth` is refused, and the server does not start. Otherwise a repository that someone cloned would choose a program that the server runs.

**Where the authorization goes.** The server runs the command at the first REST call of the run, and keeps the answer in memory. It runs it again 30 seconds before `expiresIn` ends, and once after Gerrit refuses the value in memory: the token can die early, and the reader can type a wrong password. The value reaches `curl` on standard input, as a `--config -` file, and never in the arguments, which any local user reads in `ps`. It never reaches a line of the trace, an error message, the page, the agent, the store or the configuration.

**The account.** With an authorization, the server asks `GET /a/accounts/self` once, for the email and the user name of the reader. They tell the comments of the reader on Gerrit apart (section 6.8).

**Without the command**, qreview asks the routes that read without `/a/`, as an anonymous reader. A server that lets anonymous readers see the project answers them, so the threads of section 6.8 need nothing to configure. A draft needs the authorization, or an agent with tools for Gerrit of its own (section 6.10).

**Failure.** Gerrit stays optional (section 6.4). REST turns off for the run when the command fails, when the server refuses its value twice, when `curl` is missing, or when a call times out after 5 seconds. The page then says why. The reading over ssh of section 6.3 stays, and Send is disabled. For Gerrit still works (section 5.8). A refresh runs the command again.

An answer of Gerrit opens with `)]}'` on a line of its own, which qreview drops before it reads the JSON.

### 6.7 Sending a draft

Each staged remark becomes one draft:

```sh
PUT /a/changes/myproject~12321/revisions/<revision>/drafts
```

`<revision>` is the commit of the patch set in `gerrit.patchSet`. The body is a `CommentInput` of Gerrit:

| Field | From |
|---|---|
| `path` | The file of the anchor. The commit message is `/COMMIT_MSG`, and a remark about the whole message is a remark on that file. A remark with no anchor is `/PATCHSET_LEVEL` |
| `side` | `PARENT` for the `old` side, absent for `new` |
| `parent` | On a merge, the number of the parent of the left column. Absent for the auto-merge |
| `line` | `endLine`. Absent on a remark about a file |
| `range` | `startLine`, `endLine`, and the characters when the remark has some. Absent on a single whole line |
| `message` | The newest reply of the thread, or the body of the remark when it has none. If the agent wrote that text, the line `From <agentName>:`, or `From the agent:` without a name, and a blank line come first |
| `in_reply_to` | On a reply to a thread of Gerrit, the id of the last comment of that thread when the reader sends (section 6.8). The reply takes the `path` of the comment that opens the thread, so a reply to a remark about the change goes to `/PATCHSET_LEVEL` |
| `unresolved` | `true` on a remark. On a reply, the opposite of `gerrit.resolve` |

A line of the commit message moves down by the header that Gerrit adds, the reverse of section 6.3. A remark on the left column of a diff between two patch sets has no place in Gerrit as qreview stores it, so For Gerrit is disabled there.

The answer is the draft, with its `id`. qreview writes `state: "sent"`, `id` and `sentAt`, and an event `sent`.

### 6.8 The threads of Gerrit

With REST, qreview reads the remarks of a change with two calls:

```sh
GET /a/changes/myproject~12321/comments    # published, on every patch set
GET /a/changes/myproject~12321/drafts      # the drafts of the reader
```

The drafts are not shown as remarks of Gerrit. A draft that qreview sent is a remark of the store, and its id says whether Gerrit still holds it as a draft (section 5.8).

Each comment carries an `id`, `in_reply_to`, `unresolved`, a side, a line or a range, a patch set, an author and a date. The table of what the ssh answer misses (section 6.3) no longer applies. The placement rules of section 6.3 still hold: a remark shows on the version it was posted on, with one exception below.

**An unresolved thread is carried to the newer patch sets**, as Gerrit ports it. A thread of an older patch set than the version on the right, whose last comment is unresolved, shows in the right column with `ported: true`, and its card says "From patch set N". It is placed by the rules of section 5.3, so it follows its line, or stands at the top of its file when the line is gone. A thread of the version on the left stays on the left. A remark on the whole change is not carried, and neither is a remark on the parent side when another version stands on the left. Over ssh no thread has a state, so none is carried.

**Each patch set counts its threads**, as Gerrit counts them: `posted` is the number of threads that open on it, and `unresolved` the number of those that wait. Over ssh, each remark counts as a thread, and `unresolved` is absent.

**A thread of Gerrit** is a comment and the comments that reply to it, through `in_reply_to`. It is unresolved when its last comment is unresolved, the rule of Gerrit.

**An unresolved thread that waits for the reader is work.** It waits for the reader when its last comment is of somebody else: an unresolved question that the reader asked waits for the author. The reader is the account whose email is `user.email`, or the account of `accounts/self` (section 6.6), by email or user name. Such a thread counts on every patch set, the way Gerrit counts it: on the series, on the files, in the export, and in the dialog of Fix. The thread carries `waits` for it. A resolved thread is shown grey and folded, like a done thread, and counted nowhere. A thread that holds a reply staged for Send stays open, resolved or not: that reply is work left.

**Apply** on a thread that waits, on a change of the reader with an agent that listens, asks the agent to fix that thread alone: the decision per comment of a reader who answers a review. The agent fixes the request at every site of the pattern in the commit, stages a reply that resolves the thread, and says in it the other sites it fixed. A reader who does not want the change writes why, and the agent stages that reason for the reviewer.

A reviewer waits on such a thread, so it comes first. The list of comments opens with the threads of Gerrit that wait, change by change, and a click opens one on the patch set it was posted on. The row of a change in the series says how many wait, apart from the open remarks of the review: `· 2 Gerrit · 1 ✎`. The list of comments is the list of what is left to handle, titled **To handle**: under the threads of Gerrit, the open remarks of the review, those staged for Send included. The done remarks, the remarks sent as drafts and the previous remarks wait behind one click, so the list hides no remark. The `✎` count on the row of a change and on a file counts what this list holds there, so a remark staged for Send counts until it is sent. Copy and Fix count only the work of the agent, without the staged remarks.

**A thread of Gerrit takes replies in qreview.** The reader and the agent reply as on a local thread. The store does not hold the thread, so the reply carries `parent: "gerrit:<id>"`, the id of the first comment, and a copy of the anchor of the thread on its patch set. A plain reply stays in qreview: it is the conversation of the reader with the agent. A reply For Gerrit goes out in the thread. It goes to the patch set of the thread, not to the newest version, because Gerrit keeps a thread on one patch set. `gerrit.resolve` says whether it resolves the thread.

**A staged or sent reply that resolves a thread makes it done in qreview**, before Gerrit knows. Fix does not hand that thread to the agent again.

**The Done box of a thread of Gerrit** stages a reply `Done` that resolves it. This is what the Done button of Gerrit writes. The reader then sends it with the rest.

**Ask agent** works on a thread of Gerrit as on a local one. The `ask` event names `gerrit:<id>`.

The path of the author of a change:

1. The reviewers post remarks on patch set 3.
2. The reader clicks Fix. The agent amends the commits.
3. For each thread it fixed, the agent runs `qreview stage gerrit:<id> --resolve --body "Done"`, and declares the new version with `migrate`.
4. The reader pushes the new patch set, then clicks Send.

Gerrit wants the push before the replies, so the reviewer reads a reply with the code it speaks of. When the change has a local version newer than its newest patch set, the dialog of Send says to push first. It still sends if the reader confirms.

### 6.10 Gerrit through the agent

The agent often holds credentials for Gerrit that qreview does not hold, such as a Gerrit MCP server of the Claude Code session. Without `gerrit.auth.command`, qreview uses the agent for the two things that need credentials: the drafts, and the threads that an anonymous reader does not see.

**Credentials win.** The path follows the REST status of section 6.6:

| REST status | Agent listens | Send goes |
|---|---|---|
| `ok` | either | over REST, as in section 6.7 |
| `anonymous`, `refused`, `unreachable` | yes | to the agent |
| `anonymous`, `refused`, `unreachable` | no | nowhere: Send says why |
| `off` | either | nowhere |

`GET /api/gerrit/status` says `fallback` when the agent may send, `send` for the path now, and `handed`. The page computes the path again from `fallback` and from whether an agent listens, and the dialog of Send names it.

**Sending.** The reader clicks Send, on the page, as always. The send route does not call Gerrit. It builds the `CommentInput` of each staged remark (section 6.7), keeps each one as handed, in memory, and pushes an event `send` for the change. The answer lists the remarks in `handed`. `qreview wait` returns on a `send` as on a request, with `outbox`: the number and the project of the change, and for each remark its `id`, `patchSet`, `revision` and `input`, as built at the click: a reply written later changes nothing that leaves. If the server cannot give them, for example when Gerrit no longer answers for the change, the event carries `error` and no `outbox`, and the wait still moves on. The agent creates each draft with its own tools, on the patch set `patchSet` and on the side of `input`, then reports it. A tool that cannot write on that patch set or that side gets an error report instead: a draft on another patch set lands on other lines. While the agent creates the drafts, it counts as listening for up to 10 minutes after the wait that gave it the `send`, as it does while it answers an ask, so a long Send does not read as an agent that left.

```sh
qreview sent <id> --draft <id of the draft>   # a draft on Gerrit now
qreview sent <id> --error "<why>"             # Gerrit refused it
```

A report of a draft writes `state: "sent"`, `id` and `sentAt`, as a send over REST does, and an event `sent`. A refusal keeps the remark staged, and the dialog of Send names the error. The server refuses a report on a remark that the reader did not hand: the agent carries what the reader sent, and sends nothing on its own. If the store cannot be written, the remark stays handed, and the agent can report it again. A remark handed again is pending again, for an agent that missed the first event. A Send leaves out the remarks that the agent holds, even named ones, unless its body says `again`. The top bar counts them apart, as **Agent sending**, which opens the dialog to hand them again, with `again`. A remark that the reader takes back, or that REST sends, is no longer handed, and a late report of it is refused. The store marks only a remark that is still staged, so a report that races such a change is refused too, and its draft stays on Gerrit for the reader to discard. Each Send of the page goes in one request, on the route of the series, with the ids that it sends, so one wait gives the agent the whole Send. A `send` makes every page read the state of Send again, so its counts stay right. The handed drafts live in memory: a restart of the server forgets them, and the remarks stay staged.

**The agent never publishes and never votes.** Its procedure says so. As in section 5.8, the draft is the lock: only the reader publishes, on Gerrit. The draft goes out under the account of the tools of the agent.

**Reading.** An anonymous reader misses the threads of a private change and the drafts of the reader. The agent reads them with its tools, and gives them to qreview:

```sh
qreview feed --key <key> --comments <file> [--drafts <file>]
```

A file holds the map of `GET …/comments`, path to comments, or a list of comments that each name their `path`. The server keeps them in memory, by the number of the change, and they stand in for the read of section 6.8 while REST has no authorization that works. A refresh keeps them, because only the agent can read them again. A draft that the agent reports with its id joins the drafts it fed, so the remark does not read as deleted on Gerrit. The other way round, a draft that the reader discards on Gerrit reads as deleted only once the agent feeds the drafts again, and a draft reported with no id never does: such a remark cannot be staged again until then. A fed thread that waits for the reader is in the export, as a thread that REST reads is. An event `fed` tells the page to read the threads again.

### 6.9 Opening a change from its address

```sh
qreview https://review.example.com/c/myproject/+/12321
qreview https://review.example.com/c/myproject/+/12321/3
qreview https://review.example.com/12321
```

The command reviews a change of Gerrit, with no checkout and no branch:

1. It reads the number of the change, and the patch set when the address has one. The newest patch set is the default.
2. It queries Gerrit over ssh, on the coordinates of `origin` (section 6.1), for `change:12321`. The answer gives the project, the branch, and the ref and revision of each patch set.
3. It stops when the project of the change is not the project of `origin`, and names both. A change of another project needs a clone of that project.
4. It runs `git fetch origin <ref>` for the patch set. The command line asks for it, so this is the fetch of section 1 that the user asks for. It writes `FETCH_HEAD` and objects, and no ref.
5. The series has the revision as its head. The base is the merge base with the branch that Gerrit names, rule 6 of section 3.1. The commits of the relation chain under the change come with the fetch.
6. The series is not the checkout, so the work that is not committed takes no place in it (section 3.1).

Gerrit is optional everywhere else, but not here: without an answer there is nothing to review. A query that fails, or finds no such change, stops the command with the error.

The review runs on the server of the worktree, as any other range does (section 11). The reader runs it in the worktree of the project of the change, since the fetch goes there.

## 7. Languages and colors

The colors are computed in the server by `syntect`, which reads TextMate and
Sublime grammars. The output is a list of CSS classes per row, never a color.
The colors of those classes are CSS custom properties of the bundled
stylesheet, in a light set and a dark set, so the pair costs one highlight
pass, not two. A theme file of section 10 replaces tokens of one of the
sets. The dot of the favicon keeps fixed colors, because the tab bar
belongs to the browser.

The map from extension to language is data, not code. Bundled grammars claim
the common extensions on their own. The built-in map only carries the ones
they do not:

| Extension | Language |
|---|---|
| `blk`, `blkk`, `pxc` | c |
| `pyx`, `pxd`, `pxi` | cython, or python when no Cython grammar is bundled |
| `tpl` | jinja |

A code base with its own file types adds them in `.qreview.json` at its top
level, so every reader of that repository gets the map with no setup.
`examples/languages.json` shows the shape.

Three layers decide the language of a file:

1. The user map in the configuration.
2. The default map above.
3. What `syntect` finds from the first line of the file.

An unknown extension falls back to plain text and never fails. The interface
shows the language of the file and lets the reader change it for the session.

**A grammar is data.** A `.sublime-syntax` or `.tmLanguage` file dropped in
`$XDG_CONFIG_HOME/qreview/grammars/` is loaded at startup and can be named in
the language map. A house file format therefore needs no change to this
repository and no rebuild of the binary.

**The binary carries one grammar of its own, for IOP.** The bundled set has
none. The grammar lives in `crates/qreview/grammars/`. It sits in a set of its
own: a grammar added to the bundled set costs 750 ms at every start. The
grammars of the user join the bundled set, and the lookup asks that set
first, so a grammar of the user wins.

The highlight of a file is computed once per patch set and cached in memory
for the life of the process, keyed by the blob hash. Two patch sets that share
a file therefore highlight it once.

**A parse stops where the reader stops.** It always starts at line 1, because
a block comment or a multi-line string needs the lines before it, but it goes
no further than the deepest line a diff shows. The state where it stopped is
kept beside the spans, so opening more context carries on instead of starting
again. A change near the top of a file of ten thousand lines therefore costs
the top of it and nothing else.

**A long run is read without colors.** A run of context of more than 2000
lines comes back with no syntax spans, and the interface then drops the colors
of the whole file, hunks included, for as long as such a run is open. The
spans are most of what a row weighs on the wire and each one is a DOM node, so
this is what lets a reader open a gap of any length at all. It covers the
whole file because a table colored in patches reads as a defect rather than as
a rule, and folding the gap back brings the colors straight back: they never
left the browser.

## 8. HTTP API

All routes are under `/api`, all answers but a blob are JSON, all errors carry
`{ "error": { "code": "...", "message": "..." } }`.

| Method and route | What it does |
|---|---|
| `GET /api/session` | The repository, the first batch of the series, the tool version and the commit it was built from |
| `GET /api/activity` | What the server waits on now: `{ "waiting": [{ "what", "ms" }] }`, the slow calls in flight, oldest first. It takes no lock of the session. See section 11 |
| `GET /api/trace?after=<n>` | The lines of the trace after line `n`: `{ "lines": [{ "n", "at", "ms", "what" }], "next" }`. The server keeps the last 2000. See section 11 |
| `GET /api/gerrit/status` | What the REST API allows this run: `{ "rest": "ok" \| "anonymous" \| "refused" \| "unreachable" \| "off", "reason", "base", "fallback", "send": "rest" \| "agent" \| "none", "handed": [{ "id", "key", "error" }] }`. A route of its own, so the session answers without running `gerrit.auth.command`. See section 6.6 |
| `POST /api/session/refresh` | Resolve the series again, and answer with what git holds now |
| `POST /api/series/extend` | Load the next batch. Body: `{ "count": 5, "parent": 1 }` |
| `POST /api/series/fix` | Ask the agent to fix every change of the series. See section 5.7 |
| `GET /api/changes/:key` | The change, its patch sets, its comment count |
| `PATCH /api/changes/:key` | Mark the change read, or unread |
| `GET /api/changes/:key/files?ps=2&base=parent` | The file list with the statistics, the commit message first |
| `GET /api/changes/:key/diff?ps=2&base=parent&file=...` | The hunks of one file |
| `GET /api/changes/:key/blame?ps=2&base=parent&file=...&part=recent` | Who wrote each line of the left side of the diff. With `part=recent`, only the lines that the series wrote. See section 3.7 |
| `POST /api/gerrit/commits` | The page on Gerrit of each commit that the server holds. Body: `{ "commits": [sha] }`. Answers `{ "urls": { sha: url } }`. See section 6.5 |
| `GET /api/changes/:key/lines?file=...&from=1&to=400` | A run of lines the diff left out, so the reader can open the context. A run of more than 2000 lines carries no syntax spans |
| `GET /api/changes/:key/rendered?ps=2&base=parent&file=...` | A Markdown or AsciiDoc file of the version read, as HTML, with the marks of its diff against the base. See section 3.8 |
| `GET /api/changes/:key/blob?ps=2&path=...` | A file of the tree of the version read, for the browser to draw: a figure of a rendered file, an image file of the change, or an HTML page. With `side=old`, the file on the left side of the diff, against the `base` of the diff route. Raw bytes, not JSON. See sections 3.8, 3.9 and 3.10 |
| `GET /api/changes/:key/patchsets` | The versions of the change, oldest first, and the change on Gerrit: its number, URL, project, branch, status, topic and owner |
| `GET /api/changes/:key/posted?ps=2&base=ps:1` | The remarks already on Gerrit on the two versions read, each placed in its column. Over REST, each one carries the `id` of Gerrit, `thread` (the id of the remark that opens its thread), `inReplyTo`, `unresolved` and `updated`. Over ssh, the id is made from the place, `thread` is that id, and the other three are null. A remark on the `PARENT` side stands in the left column, and has no column when another version is on the left. A remark of an older patch set whose thread waits stands on the right with `ported: true`. A placement on a range carries `startChar` and `endChar` while its lines have not moved. See sections 6.3 and 6.8 |
| `GET /api/changes/:key/mergelist` | The commits a merge brings in |
| `GET /api/comments` | Every comment of the session, in reading order |
| `GET /api/update` | Whether a newer qreview is out. Empty when nothing answers |
| `GET /api/changes/:key/comments` | Every comment of the change, placed on the version read, and the copies of the threads that moved away from a version on the screen. See section 5.6 |
| `POST /api/changes/:key/comments` | Create a remark, or a reply when the body names a `parent`. `"author": "agent"` writes as the agent, and a reply may carry `"done": true` or `"blocked": true`. `"ask": true` asks the agent about the thread once it is saved. `"gerrit": { "resolve": false }` stages it for Gerrit. A `parent` of `gerrit:<id>` replies to a thread of Gerrit. See sections 5.8 and 6.8 |
| `POST /api/changes/:key/comments/:id/ask` | Ask the agent to answer the thread of a comment. See section 5.5 |
| `PATCH /api/changes/:key/comments/:id` | Change the body, or check or clear `done` on a thread. `"gerrit": { "resolve": … }` stages the remark, and `"gerrit": null` takes it back. A sent remark refuses both |
| `GET /api/gerrit/threads` | The threads of Gerrit on each change of the series that REST answers for: `[{ key, url, pushed, drafts, threads: [{ id, patchSet, commit, file, side, line, unresolved, done, comments, replies }] }]`. `pushed` says that Gerrit holds the version the change carries now. `drafts` holds the ids of the drafts of the reader, null without an authorization. `comments` are those of Gerrit, `replies` those written here, and `done` says that one of them resolves the thread. See sections 5.8 and 6.8 |
| `POST /api/changes/:key/gerrit/send` | Send the staged remarks of the change as drafts. Body: `{ "ids": [id], "again": bool }`, every staged remark when `ids` is absent. Without an authorization, the remarks that the agent holds stay out, even when named, unless `again` is true. Answers `{ "sent": [id], "failed": [{ "id", "error" }], "handed": [id] }`. Without an authorization, the remarks go to the agent that listens, in `handed`. Refused on the Unix socket. See sections 5.8, 6.7 and 6.10 |
| `POST /api/series/gerrit/send` | The same for every change of the series. `ids` may name remarks of several changes. Without an authorization, the drafts of every change are built first, then handed together, with every `send` in one wake-up, so one wait gives the agent the whole Send. See section 6.10 |
| `GET /api/changes/:key/gerrit/outbox` | The drafts that the agent creates for the change: `{ "key", "change", "project", "url", "drafts": [{ "id", "patchSet", "revision", "input" }] }`. See section 6.10 |
| `POST /api/changes/:key/gerrit/sent` | The agent reports a handed remark. Body: `{ "id", "draft"?, "error"? }`. 409 for a remark that the reader did not hand. See section 6.10 |
| `POST /api/changes/:key/gerrit/feed` | The comments of Gerrit that the agent read. Body: `{ "comments", "drafts"? }`. Answers `{ "key", "comments": <count> }`. See section 6.10 |
| `DELETE /api/changes/:key/comments/:id` | Delete a comment and its replies |
| `GET /api/events?after=<n>` | Wait for the next writes to the store, and answer with them. The wait is held 30 seconds at most, and `wait=<ms>` holds it less: `qreview wait --timeout` passes the time it has left. With `who=agent`, `agent=<name>` names the agent for its next comments (section 5.5). See section 8.3 |
| `POST /api/migrate` | Link a new version to its previous one and move its threads. Body: `{ "from", "to", "done": [ids], "blocked": [{ "id", "body" }] }`. See section 5.6 |
| `POST /api/map` | Where places of one version stand in the next. Body: `{ "from", "to", "places": [{ "file", "side", "line" }] }`. Answers `{ "places": [...] }`, `null` for a file the new version deleted. See section 5.6 |
| `POST /api/changes/:key/fix?thread=gerrit:<id>` | Ask the agent to fix the change. With `thread`, the fix of that thread alone: the Apply of a thread of Gerrit. The event `fix` then names it in `id`. See sections 5.7 and 6.8 |
| `POST /api/changes/:key/clean` | Delete the done threads of the change |
| `POST /api/changes/:key/patchsets/fetch` | Fetch one Gerrit patch set |
| `GET /api/export?scope=change&key=...` | The export text. `json=true` gives the JSON of section 9 instead |
| `GET /api/config` | The four layers, folded |
| `PUT /api/config` | Write what the panel changed, and read them back. It never writes `agent` |
| `GET /api/view` | The version that the page shows, section 5.5, and the series: `{ "reading": { "key", "commit", "base", "patchSet", "subject" }, "series": [{ "key", "changeId", "subject", "commit" }] }`. `reading` is `null` before a page opens a change. `qreview target` prints it, with `head` added |
| `PUT /api/view` | The page names the version it shows, at each move of the reader. The server keeps the newest one, in memory. Refused on the Unix socket |
| `GET /api/agent` | The agent process of section 1.1: `{ "state": "absent" \| "running" \| "exited" \| "failed", "code", "reason", "command" }`. `command` is null when the configuration names none. Refused on the Unix socket |
| `POST /api/agent/start` | Start the agent, or start it again once it exited. `409` while it runs, `400` when the configuration names no command. Refused on the Unix socket |
| `POST /api/agent/stop` | Stop the agent: `SIGHUP` to its process group, `SIGKILL` after 3 seconds. Refused on the Unix socket |
| `GET /api/agent/tty` | A WebSocket on the terminal of the agent. The server sends the output as binary frames, the kept output first, and `{ "reset": true }` as a text frame when a new process starts, so the page clears its screen. The page sends keys as binary frames, and `{ "resize": { "cols", "rows" } }` as text frames. Refused on the Unix socket, and refused when `Origin` is not the address of the server |

One static route sits outside `/api`: `/` serves the interface. The themes
reach the page as a map in the configuration, not as a stylesheet.

`ws` says which whitespace to leave out, the levels of Gerrit that git gives:
`keep` none, `trailing` the whitespace at the end of a line
(`--ignore-space-at-eol`), and `ignore` all of it (`-w`). Without `ws`, the
configuration decides: `diff.ignoreWhitespace` is `none`, `trailing` or `all`,
and `true` or `false` from an older file still reads. `ps` names the patch
set to read, and the last one is the default. `base`
takes `parent` (the default), `ps:<n>` to read one patch set against another,
and on a merge `automerge` (its default) or `parent<n>`, one for each parent
the merge carries.

One file at a time on the diff route. A change with 200 files must not build
200 diffs to show the first one.

`GET /api/session` catches up with the working tree, and nothing else: a page
load must not walk the history a second time. `POST /api/session/refresh` is
the reader asking outright, so it resolves the head and the base again, and
replays the batches the reader had loaded.

### 8.1 One list, four counts

`GET /api/comments` answers with the comments of every change, in the order
of section 9: the oldest commit first, and inside it the order of the
export. The interface counts from that one answer, and from nothing else:
the two copy buttons, the changes in the series, the files of a change, and
the pane that lists the remarks. Four numbers computed four ways are four
numbers that end up disagreeing.

It also means a count is right the moment a remark is written, which a
number the server put in the file list would not be.

### 8.2 The place in the fragment

The address bar says where the reader is:

```
#change=<key>&file=<path>&ps=<n>&base=<base>&view=file
```

`file`, `ps`, `base` and `view` are there only when they say something.
`view=file` is the page of one file in the Gerrit-like layout (section 8.3). A path keeps
its slashes and `ps:2` its colon, because neither one means anything in a
fragment; every other character is escaped, so a file with a `&` in its name
comes back whole.

The browser then owns the history of the review. Back and forward walk the
changes, the files and the versions that were read, and a reload comes back
to the last place rather than to the newest change.

The fragment, not the path, for two reasons. The query already carries the
session token, and the server answers one address: a path of its own would
need a route for every place, and a reload would ask the server for a page it
does not have.

A move writes twice. The place the reader is going to is pushed when they
click, so Back answers at once, and the place the move landed on replaces
that entry. Opening a change lands on a file of it, and that is one place,
not two.

A fragment that names a change the series does not hold is not a failure. The
newest change opens, the way a run with no fragment starts.

### 8.3 The Gerrit-like layout

`ui.layout: gerrit-like` lays the page out as Gerrit does, with its two pages.

**The change page.** Three boxes on top: the Change Info, the whole commit
message, and the relation chain. Then the patch set bar, and two tabs, Files
and Comments. No file opens by itself.

- **Files** is a table with the columns of Gerrit: the path, the comments,
  the size and the lines. A click on a row opens its diff under the row, and
  a second click closes it. A click on the name of the file opens its page.
- **Comments** lists every thread of the change, every patch set together,
  by file: the threads of Gerrit, which only REST gives, and the remarks of
  the review. Unresolved shows those that wait, and All the resolved ones
  too. It opens on Unresolved when something waits. A click on a row opens
  the page of its file, on the remark.

**The page of one file.** The diff page of Gerrit. On top, the number of the
change, its subject, and a picker of the files of the change; on the right,
`File X of N` with Prev, Up and Next. Under it, the patch set bar, then the
diff. `[` and `]` walk the files, and `u` goes up to the change page, where
the file stays open under its row. The page is `view=file` in the fragment,
so Back returns to the change page.

**The file pane.** On the left of both pages, the files of the change, as
the series pane of the classic layout lists them, and no list of changes.
A click on a file opens its page. Under the files, the comments to handle
in the whole series, the same list as at the foot of the series pane. A
click on a comment opens the page of its file, on the comment.

The change page lists the files already, so the pane starts closed there
and open on the page of a file. The button at the left of the top bar
opens or closes it, and changes the choice of the page it stands on only.
The browser keeps the two choices apart from the one of the series pane,
and shares the width with it. `/` goes to the filter of the pane while it
is open. Below 50em of the window, the pane is a drawer, as the series
pane is.

The classic layout has neither page: its series pane and its one diff stay
as they are.

### 8.3 Events

Two parties write to the store now, and each must see what the other wrote
without a reload. The server is the only writer of the store, so it knows
every write the moment it is made. It numbers them, and keeps the last few
hundred in memory.

`GET /api/events` with no `after` answers at once, with no event and the
number to start from. `GET /api/events?after=<n>` answers at once with every
event numbered above `n`, or holds the request until one comes, for at most 30 seconds, and then
answers with an empty list. Each answer carries the number to ask after
next, `agent`, true while an agent listens, `working`, true while it
works on a fix (section 5.7), and `left`, true when an agent listened to
this server and listens no more. An agent listens while a `qreview wait`
is open, during a fix, and for ten minutes after an `ask` that it has not
answered with a new wait: a long answer is not leaving. After a wait that
answered, it listens for 30 seconds more, the time to start the next one.
After a wait that it hung up on, its `qreview wait` stopped, and it listens
for 5 seconds more. An agent that arrives or hangs up wakes the waits of
the pages, and a page wait answers when that grace runs out, so the page
hears of it at once and not at the end of its wait.

Each answer also carries `process`, the state of the agent process of section 1.1 (`absent`, `running`, `exited` or `failed`), so the pane and the top bar follow it. A start, an exit and a stop wake the waits of the pages.

Each answer also carries `state`, a digest of `agent`, `working`, `left`, `task` and `process`. A page wait sends back, as `state=<digest>`, the `state` of the last answer that the page got. If the digest changed since, the wait answers at once. An agent can arrive or leave between two waits of a page, when no wait is there to wake, and the next wait hears of it this way. A wait with no `state` holds as before.

`task` names what the agent does: `{ "kind": "fix", "key" }` during a fix,
with an empty key on a fix of the series,
`{ "kind": "answer", "key", "id" }` after an `ask` that reached a listening
agent, and `null` otherwise. A fix comes first: a question asked during a
fix does not hide it. A new wait of the agent ends the task. The top bar of
the page names the task, with the subject of the change or the start of
the remark, and a click on it opens the change or the thread. A fix of the
series names the series, and opens nothing.

While `agent` is true and no task runs, the top bar of the page says that
the agent is connected. When `agent` turns false, the page sends a browser
notification. While `left` is true, the page says that the agent stopped
listening, and to ask it to run `qreview wait` again. When the agent is the child of section 1.1 and its process no longer runs, the banner offers to start it again instead. An `after`
the server no longer holds, because it restarted or the
event fell out of memory, answers with `"reset": true`, and the reader reads
everything again.

```ts
type Task = { kind: 'fix' | 'answer'; key: string; id: string | null };

type Event = {
  seq: number;
  kind: 'comment' | 'reply' | 'edited' | 'done' | 'deleted' | 'refresh' | 'ask'
      | 'migrated' | 'fix' | 'clean' | 'idle' | 'sent'
      | 'send' | 'sendFailed' | 'fed';
  author: 'reader' | 'agent';
  key: string;             // the change, empty on a refresh, an idle,
                           //   and a fix of the series
  id: string | null;       // the comment, absent on a refresh
  from?: string;           // on a migrated: the old version,
  to?: string;             //   the new one,
  fromKey?: string;        //   and the key the old one was kept under
};
```

A write names its author: in the body of a comment or of an edit, and as
`?author=agent` on a delete and on a refresh, which carry no body.

The interface holds one such request open, with `who=reader`, and reloads the comments of a
change when an event of the agent names it, or once at the end of a fix
(section 5.7). `qreview wait` holds one too, with `who=agent`, and
returns on the first request of the reader: an `ask`, never a mere write. One route serves both, so there is
one way to learn of a write.

When the wait of the page reaches no server, or the server refuses its
token, the server stopped. The page asks once more a second later, then
stops listening. A new server has a new token, so this page never reaches
it again. The page then closes its tab, unless the browser holds unsaved
remarks. A browser lets a script close only a tab that a script opened, or
a tab with one entry in its history. Where the tab stays, a banner says
that the server stopped, and to close the tab, and the title of the tab
starts with `⏹`.

The icon of the tab carries a dot for the state of the review, the most
urgent first: red when the server stopped, blue while the agent works on a
task, orange when the agent left, green while it listens. With no agent,
the icon is the plain logo. A reader sees it from another tab, where the
top bar is out of sight.

### 8.4 A narrow window

The page fits a window of 360 px, so a reader can review from a phone. It
uses the breakpoints of Gerrit, and the desktop page does not change above
them.

- **The work column follows its own width,** not the width of the window,
  through a CSS container query. The series pane and the agent pane take
  part of the window, and the column must react to that too.
- **Below 75em of the column,** the Gerrit-like change page puts the
  commit message over the relation chain, beside the Change Info.
- **Below 50em of the column,** the change page is one column, the bars
  wrap, the file table drops its size bars, and the rendered page of a
  Markdown or AsciiDoc file goes under the diff.
- **Below 50em of the window,** the series pane of the classic layout is a
  drawer over the diff. It closes when the reader picks a file. The width
  of the pane that the browser keeps applies only to a wide window.
- **Below 850 px of the window,** the diff opens unified, as on Gerrit.
  The reader can switch to side by side for this window. The preference
  stays as it is.
- **The top bar** moves its buttons into a menu when they do not fit. Its
  width decides, not a breakpoint, because the counts change it.
- **On a touch screen,** each button is at least 44 by 44 px.

Only a block of code scrolls sideways, never the page. A remark in a
narrow column stays as wide as the column while its code scrolls.

## 9. Export for a Claude session

Two ways out: a button in the interface that copies to the clipboard, and
`qreview export` on the command line.

The format is Markdown, made to be pasted into a session. It opens by saying
where the review comes from and what is being asked, because the thing that
reads it has no other context:

````markdown
## Review: myproject@main, commit af448g1500

I reviewed this commit and left the comments below. Please address them.
Each comment is about the lines marked `>`; the lines around them are
context only.

Change: net: fix the retry loop
Patch set 2 · 2 comments

1. `src/net.blk:42`

   ```c
     40 |     rc = connect(fd, addr);
     41 |     if (rc < 0) {
   > 42 |         for (;;) {
     43 |             rc = read(fd);
     44 |         }
   ```

   This loop retries forever when the socket is closed.

2. The change as a whole

   The error paths in this file never log the errno.
````

A series of several changes carries one heading per change under the same
opening. A series with one reviewed change reads as that change, because
calling one commit a series helps nobody.

Rules for the format:

- The comment follows the code, never the opposite. The reader needs the
  context first.
- The lines a comment covers carry a `>` at the left edge of the excerpt,
  and the opening says so once. A reader that does not count gives every
  line the same weight, and a remark then lands on the line it fits best
  rather than on the one it was written on.
- A place on the old side reads `` `src/net.blk:42` (before the change) ``.
  A deleted line has no number in the new file, and the excerpt above it
  comes from the version before the change.
- A range that opens or closes inside a line quotes the text it covers,
  after the place: `` `src/net.blk:42`, on `for (;;)` `` on one line, and
  `` `src/net.blk:42-43`, from `for (;;) {` to `rc = read(fd);` `` over
  several. The text, not the columns: the reader can act on the text, and a
  column is a count in units it does not know. Bounds that fall on the ends
  of the lines quote nothing, because the lines say it already. A text that
  occurs more than once on its line says which one: `` on the second `%d` ``.
- A remark alone, by the reader, carries no author: it reads the way it did
  before threads existed. A remark of the agent opens with
  `(written by the agent)`.
- A reply follows its remark, in the order it was written, as
  `Reply from the reader:` or `Reply from the agent:` and its body. A blocked
  reply of the agent adds `(waiting for an answer)`.
- When a thread holds a reply, the opening adds one sentence: "Some comments
  hold a conversation; when the last reply is a question to you, answer it
  instead of changing the code."
- Only open threads are in it. A done thread is left out, the way a previous
  one is, and the line under the count says how many.
- The comments are numbered, so the answer can name one.
- The export names the commit and the patch set, so the session knows the
  state the remarks were written against.
- Only the current remarks are in it: the ones written on the sha the change
  carries now. A previous round is over, and an agent that reads it again
  redoes work that is done. A line under the count says how many were left
  out.
- An unresolved thread of Gerrit is in it, at its place (section 6.8). It
  opens with `Remark from <name> on Gerrit:`, and a reply in it reads
  `Reply from <name> on Gerrit:`. A thread posted on another patch set than
  the one the export names says so after its place, `(patch set 3)`, and
  takes its excerpt from that patch set. The opening adds one sentence:
  "Some comments come from reviewers on Gerrit, and name them."
- A remark staged or sent for Gerrit is not in it (section 5.8). It is a
  message to a colleague, not work.
- The change of a colleague (section 5.9) gets the same opening as a
  change of the reader. The export of a series asks once: "I reviewed this
  series and left the comments below. Please address them."

The comments are ordered the way a reader walks the code:

- the commits from the oldest to the newest, which is the order they were
  written in and the order they will be corrected in;
- inside a commit, the files in alphabetic order, with the commit message
  before them, and a remark about the whole change before that, because it
  belongs to no file;
- inside a file, top to bottom. Two remarks on one line keep the order they
  were written in.

**`qreview export --json`** prints the same threads, in the same order, for
a program. The Markdown names a comment by its number, which changes when a
remark is added; the JSON names it by its `id`, which a command of section
11 can act on.

```ts
type ExportJson = {
  repo: string;
  changes: {
    key: string;
    subject: string;
    commit: string;
    patchSet: number;
    own: boolean;          // false on the change of a colleague, section 5.9
    threads: {
      id: string;          // "gerrit:<id>" on a thread of Gerrit
      place: string;       // "src/net.blk:42", the way the Markdown says it
      side: 'old' | 'new' | null;
      line: number | null;
      patchSet: number;    // the patch set the thread was written on
      excerpt: string;     // the excerpt of the Markdown, `>` marks included
      blocked: boolean;
      comments: {
        id: string;
        author: 'reader' | 'agent' | 'gerrit';
        name: string | null; // the reviewer, on a comment of Gerrit
        body: string;
      }[];
    }[];
  }[];
};
```

## 10. Configuration

Four layers, the later one wins:

1. The defaults built into the tool, including the language map.
2. The file that `QREVIEW_SITE_CONFIG` names, when the variable is set: the configuration of the site.
3. `$XDG_CONFIG_HOME/qreview/config.json`, found with the `directories` crate.
4. `.qreview.json` at the top level of the repository, when it exists.

**The site.** A team that cannot write in the home of each reader sets `QREVIEW_SITE_CONFIG` in a shared shell profile, and keeps one file on a shared disk. Updating that file updates every reader, at their next run. The file holds every key a user file holds, `gerrit.auth` included: a reader controls their environment as they control their home. A user file overrides it key by key. When the variable names a file that cannot be read, such as a share that is not mounted, qreview says so on standard error and goes on without it. The panel of preferences never writes it.

```json
{
  "languages": { "blk": "c", "pxc": "c" },
  "gerrit": { "enabled": true, "branch": null, "url": null, "auth": null },
  "series": {
    "maxCommits": 50,
    "guessMax": 10,
    "batchSize": 5,
    "integrationBranch": null
  },
  "ui": { "diff": "unified", "theme": "system", "layout": "classic" },
  "update": { "url": "https://api.github.com/…/releases/latest", "token": null },
  "agent": { "command": null, "autostart": false, "env": {} },
  "diff": {
    "context": 10,
    "wrap": false,
    "ignoreWhitespace": "none",
    "tabWidth": 8,
    "fontSize": 12,
    "syntax": true,
    "showWhitespace": true
  }
}
```

`gerrit.url` is the web address of the Gerrit server, for its REST API. It is needed only when the server gives no `url` in its answers (section 6.6). It holds no password, and no key of the configuration does.

`gerrit.auth.command` names the program that gives the authorization of REST (section 6.6). Only the file of the site or of the user may set `gerrit.auth`: a `.qreview.json` that sets it is refused.

`agent.command` names the agent that qreview can start (section 1.1), as an argument list such as `["claude", "/qreview"]`, with no shell. `null` takes the feature away: no pane and no route that starts a process. `agent.env` adds variables to the environment that the agent inherits. `agent.autostart` starts the agent with the server; it is false by default, and `--agent` and `--no-agent` override it for one run. Only the file of the site or of the user may set `agent`: a `.qreview.json` that sets it is refused, because a repository must not run a program on the machine of the reader who opens it. The panel of preferences shows it and never writes it.

Ten lines of context, not the three git gives: three is too few to judge a
change.

**A theme is a file.** Each `*.css` file in `$XDG_CONFIG_HOME/qreview/themes/`
defines one theme, and the name of the file without `.css` is the name of
the theme:

```css
/* themes/dracula.css */
:root {
  color-scheme: dark;
  --page: #282a36;
  --tok-keyword: #ff79c6;
}
```

The file is a strict subset of CSS: one `:root` block and comments, nothing
else. `color-scheme` is required, `light` or `dark`. It picks the built-in
palette that the theme starts from, and the mode that the rest of the page
follows. Each other declaration replaces one token of that palette: its
name is in the list of tokens of the stylesheet, and its value is a hex
color. Anything else makes the whole file unreadable: another selector,
an at-rule such as `@import`, a function such as `url()`, an unknown
property.

The server parses the file and keeps the map of tokens. It never sends the
text of the file to the page. The page builds its own rule from the map, so
a theme can hold nothing but checked colors.

A theme name is 1 to 32 lowercase letters, digits and `-`, and starts with
a letter or a digit. `system`, `light` and `dark` are the built-in values
and name no file. A file larger than 64 KiB is left out. The directory is
not read recursively, and a name that starts with a dot is skipped.

**qreview carries themes.** The files of `crates/qreview/themes/` are
embedded in the binary and parsed by the same parser at startup. A test
parses each one, so a bundled theme that breaks the subset fails the build.
A file of the user replaces the bundled theme of the same name as a whole,
not token by token. If that file does not load, the bundled theme stays. A
bundled name is not reserved: only `system`, `light` and `dark` are.

`ui.theme` picks the theme: `system`, `light`, `dark`, or the name of a
bundled theme or a theme file. The Preferences panel lists the built-in
values, then the theme files of the user, then the bundled themes.

**A broken theme never stops the tool.** This is the one exception to the
rule that a wrong configuration refuses to start: a theme changes only the
colors, and the review works without it. The server writes the error in its
terminal and goes on:

- A theme file that cannot be read is left out, and the error names the
  file, the line, and what the subset allows. The other themes still load.
- If `ui.theme` names no theme that loaded, the tool falls back one layer:
  from `.qreview.json` to the file of the user, then to the file of the
  site, then to `system`. Each
  fallback writes an error that names the file, the value and the themes
  that loaded.

A repository may name a theme in `.qreview.json`, but only a bundled theme
or a theme that the user holds: themes are read from the binary and from the
directory of the user, never from the repository. A repository cannot bring colors of its own.

`config.json` keeps what the user wrote. `GET /api/config` answers the
theme that the tool really uses, after the fallback. A `PUT /api/config`
that names no loaded theme is still refused with a 400, because the panel
offers only the themes that loaded.

The themes directory is read at startup, and again at each page load and
each save. An edited theme shows when the page is loaded again, with no
restart. An error that the tool already wrote is not written again.

The answers of `GET /api/session` and `/api/config` carry the bundled
themes and the loaded themes of the user in `ui.themes`, as
`{ name: { base, colors, bundled } }`. `bundled` is false for a file of the
user, even when it replaces a bundled theme. That key is an output
only: `config.json` cannot hold it.

If `.qreview.json` names a loaded theme, it wins over the panel, as for
`ui.diff`. The choice of the panel is saved, but it does not show in that
repository.

`ui.layout` picks the layout of the page: `classic`, the default, or
`gerrit-like`, which follows the change page and the diff page of Gerrit
(section 8.3). A save refuses any other value.

`PUT /api/config` writes the `diff` and `ui` sections into the file of the
user, and nothing else. It never writes a theme file. The panel sends only
the fields that the reader touched. A value that it shows may come from
`.qreview.json`, or be a fallback, and a save must not copy it into the
file of the user, where it would reach every other repository. A language map that
somebody put there by hand stays where it is. The answer is the four
layers folded again, so it says what the tool will really use and not what
was asked for.

A key nobody knows is refused, and the error names it. A configuration that
is silently ignored is worse than one that refuses to start, because nobody
notices the typo. `examples/` holds a copy of both files.

A language map is merged, not replaced: a repository adds its own file types
without repeating the ones the tool already knows.

`update.url` is the address that says which release is the newest. It
defaults to the releases API of the project on GitHub, which is where the
tool is published. An empty address asks nobody, and that is how the check
is turned off. A fork writes its own.

The address must answer with JSON holding `tag_name`, and `html_url` for
the page to link to. That is what the releases API of GitHub answers with.
`update.token` is sent as `Authorization: Bearer`, for a fork that is not
public.

`curl` asks, with a three second cap, once for the life of the run and only
after the interface has painted. Every failure is silence: no network, a
server that is down, a token that is refused, curl that is not installed.
Nothing of that is worth a word to a reader who came to read a diff.

### 10.1 What the browser keeps for itself

Some state belongs to the screen in front of the reader, not to the tool.
The browser keeps it under `qreview.*` in its own storage, and the
configuration file never sees it:

| Key | What it holds |
|---|---|
| `qreview.side` | The series pane is shown or hidden |
| `qreview.side.width` | How wide the series pane is |
| `qreview.comments.height` | How tall the list of comments is |
| `qreview.blame` | The blame column is on or off |
| `qreview.drafts` | Remarks typed and not saved, by change, file and line, and replies and edits by thread |
| `qreview.agent` | The agent pane is shown or hidden |
| `qreview.agent.width` | How wide the agent pane is |

A size dragged with the mouse would be a poor thing to write to a file that
the command line reads, and the same file on two screens would be wrong on
one of them. Losing this state costs a drag, and nothing else.

## 11. Command line

```
qreview                       review the current series
qreview <rev>                 review one commit
qreview <revA>..<revB>        review a range
qreview <gerrit-url>          fetch a change of Gerrit and review it, section 6.9
qreview <rev> --prev <sha>    add a local patch set, repeatable
qreview --base <rev>          set the base of the series
qreview --no-gerrit           skip the Gerrit query
qreview --no-open             start the server, print the URL, open nothing
qreview --port <n>            use a fixed port
qreview -v                    print the series and the files before the URL
qreview --trace               print on standard error what the work costs
qreview --agent               start the agent of agent.command with the server
qreview --no-agent            do not start it, whatever agent.autostart says
qreview export [--key <id>]   print the export text to stdout
qreview export --json         the same threads as JSON, with their ids
qreview list                  list the stored reviews of this repository
qreview skill                 print the procedure of an agent, for this release
```

**The commands of the agent.** They write as the agent, through the server
that runs on the repository:

```
qreview comment <place> --body <text> [--key <id>] [--gerrit]
                              write a remark on the newest version
qreview stage <id> --body <text> [--resolve]
                              stage a thread, with its text for Gerrit as its newest reply
qreview reply <id> --body <text> [--done] [--blocked]
                              reply to a thread
qreview wait [--agent <name>] [--after <n>] [--timeout <s>]
                              print the next requests of the reader as JSON
qreview refresh               read the repository again, as the ⟳ button
qreview target                print as JSON the version that the page shows, the series and HEAD
qreview migrate --from <old> [--to <new>] [--done <id>,...] [--blocked <id>=<text>]...
                              declare a new version and move its threads
qreview sent <id> [--draft <id>] [--error <text>]
                              report a remark of a send event, section 6.10
qreview feed --key <id> --comments <file> [--drafts <file>]
                              give the comments of Gerrit that the agent read, section 6.10
```

`<place>` is `<file>`, `<file>:<side>:<line>` or `<file>:<side>:<from>-<to>`,
with `<side>` `old` or `new`, the place of section 4. A file alone writes a
remark about the file. A path may hold a colon: the side and the line are
read from the right. `--key` names the change; without it, the change is
the newest one of the series that touches the file. A body of `-` is read
from standard input, so a long answer needs no quoting.

`--gerrit` stages the remark for Gerrit (section 5.8). On the change of a colleague, `comment` stages without the flag, and falls back to a plain remark where Gerrit does not hold the version (section 5.9). `stage` writes a staged remark at the place of the thread `<id>`, for the text that the reader asked the agent to word. The thread must sit on the newest version of its change: on an older one, its place may not exist any more, and `stage` refuses and names `comment --gerrit`. When `<id>` is `gerrit:<id>`, a thread of Gerrit, it writes a staged reply in that thread, and `--resolve` resolves it (section 6.8). `reply` takes a `gerrit:<id>` too, for a reply that stays in qreview. No command sends on its own: the reader does, in the page. `sent` reports a remark that the reader handed to the agent (section 6.10).

`comment`, `reply` and `stage` print the comment they wrote, its `id` included.
`wait` prints `{ "events": [...], "next": <n> }`. It returns on a request
only: an `ask`, a `fix` or a `send` event, never a remark being written,
changed or deleted. A `send` carries `outbox`, the drafts to create.
Each request carries `thread`, the remark and its replies in order, empty
when the thread was deleted since. `next` is the `--after` of the next
wait, so no request made between two waits is missed. Without `--after`, it waits
from now. It exits 0 with events, and 1 when the time runs out. It has no
time limit unless `--timeout` sets one. A `"reset": true` says the server restarted: read the review
again with `export --json`.

`wait` stays attached across a stop of the server. When no server answers,
it looks for one every second until the time runs out, so it attaches to a
server that the user starts again. When the server it waited on stops and
another one starts, it answers `"reset": true`. When `--timeout` is set and
no server comes before the time runs out, it fails with the message to run
`qreview`.

**The server of a worktree.** The worktrees of a clone share one store
(section 5.1), but each one runs a server of its own. `<worktree-id>` is the
first 16 hexadecimal characters of the SHA-256 of the real path of the top
level directory of the worktree. At startup the server writes
`server-<worktree-id>.json` beside `repo.json` in the directory of the
repository, with mode `0600`:

```json
{ "pid": 41207, "port": 38412, "token": "...", "socket": "/tmp/qreview-1000/4f5959a8bfd8b629-c710c85489f3b4c3.sock" }
```

It removes the file, and the socket, when it stops. The commands above
read the file of their worktree to find the server, and try the socket
before the port.

**The git directory.** A devcontainer shares the project with the machine, at the same path, but not `/tmp` nor the store. So the server also makes `<git-dir>/qreview/`, with mode `0700`, in the git directory of the worktree (`git rev-parse --absolute-git-dir`, which a linked worktree has of its own). It listens there on `agent.sock`, and writes `server.json`, the same address with that socket, with mode `0600`. It removes both when it stops. The commands read that copy first, then the file of the store. A socket path longer than a Unix socket takes is bound and reached relative to the working directory. Only this repository is exposed, and only while the server runs: any process that reads the repository can drive the review, as the page does, including a fetch of a patch set from Gerrit with the key of the user. A directory that is not the user's, or that others can enter, is refused. The server goes on without it, and says so. None of them starts a server, and each says to run
`qreview` when no server answers. A file whose server does not answer is a
stale one, left by a crash, and is ignored.

`qreview` itself reads it too. When a server already answers on the
worktree, it prints that URL and stops, and opens no second tab: an agent
that starts qreview twice gets the review that is open. Reviewing another
range in the same worktree means stopping that server first.

**The review of a change of Gerrit** (section 6.9) runs on the server of the worktree, like any range. A second `qreview <gerrit-url>` in that worktree prints the URL of the server that runs, and says to stop it first. `qreview export` asks the server that runs for the export, with `GET /api/export`, since only that server knows a series that it fetched: `json=true` gives the JSON of `export --json`. Without a server, the export reads the store.

Two servers can then write one store. Each read of a change file and the
write that follows it hold a lock on the file `lock` in the directory of
the repository, so two writes that cross never lose one of them. A server
does not see the writes of the other one until its page reads again.

**The trace.** `--trace`, or `QREVIEW_TRACE=1`, prints one line per piece of
work to standard error: every git child process, every highlight pass, every
diff parse, and every HTTP request with the status it answered. Each line
carries the time since the process started and what the work cost, so a slow
read is measured and not guessed. Standard output stays clean, because
`export` writes there. The token never appears in a line, and neither does the authorization of Gerrit.

The server keeps the last 2000 lines in memory in any case, `--trace` or not. The **Trace** window of the page, which the version in the top bar opens, shows them and the new ones as they come, without a restart. The slow calls, those that cross the network (a query of Gerrit over ssh or REST, a `git fetch`), also say when they start. While one runs for more than 300 ms, a quiet chip in the top bar names it and how long it has waited, so a slow link reads as work and not as a broken page. The requests of the Trace window and of the chip make no line.

## 12. Build and distribution

`make` is the entry point. It calls `npm` for the interface and `cargo` for
the rest.

| Target | What it does |
|---|---|
| `make setup` | `npm ci`. Needed once, and after a lockfile change |
| `make dev` | The Rust server on a fixed port, and Vite with a proxy on `/api` |
| `make build` | `vite build`, then `cargo build --release` |
| `make check` | The whole gate. The only command to run before a commit |
| `make test` | `cargo test` and `vitest run` |
| `make e2e` | The browser tests, against the real binary |
| `make shots` | Screenshots of the interface, into `web/e2e/.shots` |
| `make fmt` | `cargo fmt` and `prettier --write` |
| `make install` | The binary into `~/.local/bin` |
| `make dist` | The `x86_64-unknown-linux-musl` binary, for a colleague. It adds the target if it is missing |

`make check` runs, in this order: `npm run lint`, `npm run format:check`,
`npm run test:run`, `npm run build`, `cargo fmt --check`, `cargo clippy -- -D
warnings`, `cargo test`, `cargo build --release`, then the browser tests.

**The interface is built before every Rust step.** The binary embeds
`web/dist`, so nothing on the Rust side compiles until that directory exists.
`npm run build` also runs `vue-tsc`, so the type check has no step of its
own.

Node is needed to **build** the interface. It is not needed to run qreview.
The release artifact is one static binary.

**The static build needs no C toolchain.** Rust links `musl` with its own
bundled linker and crt objects, so `musl-gcc` is not a prerequisite. Measured
on the scaffold: 1.9 MB, `statically linked`, and it serves the interface with
`web/dist` deleted.

The target itself belongs to rustup, not to asdf. `.tool-versions` pins a Rust
version and knows nothing about targets, so `make dist` runs `rustup target
add` when the target is missing. asdf installs Rust through rustup and points
`RUSTUP_HOME` at its own directory, so this works under asdf, and the target
lands inside the asdf install. Only `dist` does this. `build` never touches
the toolchain.

A debug build serves the interface from `web/dist` on disk. A release build
embeds it. So `make dev` gives Vite hot reload against the real server, and
`make build` gives the single file.
