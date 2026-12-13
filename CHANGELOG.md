# Changelog

All notable changes to **qreview** are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the versions
follow [Semantic Versioning](https://semver.org/).

The version policy is in [CONTRIBUTING.md](./CONTRIBUTING.md).

Changes that wait for a release are not written here. Each one is a file under
[`changelog/`](./changelog/), in the group it belongs to. See
[`changelog/README.md`](./changelog/README.md).

<!-- The release script writes new versions under this line. -->

## [0.23.1]

### Fixed

- Two qreview servers open in the same browser keep their sessions. Each
  page used to overwrite the cookie of the other, and the other tab lost its
  server until the next reload.

## [0.23.0]

### Added

- **File pane in the Gerrit-like layout** — the page of a file lists the files
  of the change and the comments to handle on the left. The `«` button of the
  top bar closes the pane. The change page starts without it, and keeps its
  own choice.

### Fixed

- An agent command that runs as soon as `qreview` prints its address finds the
  server. Before, the command could say that no server runs, because the
  server printed the address before it wrote the file that the command reads.
- In the Gerrit-like layout, the wheel at the end of the change page no
  longer scrolls the whole window, which hid the top bar and left an empty
  band at the bottom.
- A long series on a slow Gerrit lost its patch sets. qreview asked about
  every change in one query, which ran past the 5-second timeout, so every
  change read as never pushed: no change number, no For Gerrit box. qreview
  now splits the series into queries of 10 changes and runs 4 queries at a
  time, so it still asks about every change.

## [0.22.0]

### Added

- **Agent pane** — qreview starts the agent of `agent.command` in a
  terminal pane beside the review. `agent.autostart` or `--agent` starts
  it with the server.
- **The agent works on the commit that you read** — the page tells the
  server which change and patch set it shows, and `qreview target` prints
  it. The agent reads that commit, not `HEAD`, which matters with
  `qreview <gerrit-url>`. It writes the findings of a review skill as
  remarks instead of changing the code.
- **HTML pages** — Show rendered draws an HTML file beside its diff, in a
  frame that runs no script and loads nothing from the network. A warning
  says that styles, images and fonts in other files do not load.
- **Images** — an image of a change is drawn: the new version of an added
  image, the old version of a deleted one, and both side by side for a
  changed one, each with its size in pixels and in bytes. An SVG keeps its
  text diff, and Show rendered draws it.
- **Small screens** — the page fits a window down to 360 px, such as a phone.
  It follows the breakpoints of Gerrit. The Gerrit-like change page stacks
  its boxes, the series pane of the classic layout becomes a drawer, and the
  diff opens unified below 850 px. Each button takes a finger on a touch
  screen. The page itself never scrolls sideways. Only a block of code does.

### Changed

- The Send and Fix dialogs have buttons beside Enter and Esc, and each dialog
  fits a small screen and scrolls inside itself.
- The buttons of the top bar go into a "⋯" menu when the window is too narrow
  for them. Send to Gerrit stays in the bar.

### Fixed

- The Change Info line of the classic layout wraps on a narrow window. It
  stayed on one line and pushed the page sideways.

## [0.21.0]

### Added

- **Mode changes** — a file whose mode changed shows the old and the new mode,
  such as "Mode changed from 100644 to 100755 (executable)", as on Gerrit.
- **Change info** — the change page shows what Gerrit knows of the change: its
  number, status, owner, repository and branch, topic, and the count of its
  remarks.
- **Gerrit-like layout** — set Layout to Gerrit-like in Preferences. The page
  follows the change page and the diff page of Gerrit. The change page holds
  the Change Info, the commit message, the relation chain, and two tabs: Files
  and Comments. A click on a file row opens its diff under the row, a click on
  its name opens the page of the file, with Prev, Up and Next. The Comments
  tab lists every thread, unresolved or all. The classic layout stays the
  default.
- **Carried Gerrit threads** — an unresolved thread of an older patch set
  shows on the newer one, marked "From patch set N", as Gerrit ports it.
  This needs REST: over ssh no thread has a state.
- **Gerrit remark counts** — each patch set and each file show how many
  remarks Gerrit holds on them. If an older patch set holds remarks and the
  version on the screen holds none, the patch set bar offers to compare them.
- **ssh note** — the change info says when the Gerrit remarks came over ssh,
  and that `gerrit.auth.command` reads them over REST with their side, range
  and state.
- **A rendered pane of any width** — drag the bar between the diff and the
  rendered file to give either one more room. The browser keeps the width.
- **Whitespace levels** — "Ignore whitespace" takes none, at the end of a
  line, or all, as Gerrit's levels do. A configuration that says `true` or
  `false` still reads.
- **Whitespace marks** — a tab shows as `»`, and the spaces at the end of an
  added line show in red, as on Gerrit. "Show tabs and trailing whitespace"
  in the preferences turns them off.

### Changed

- Fix this change, Fix the series and the export now work on the change of a
  colleague. You decide whether to amend it or to send remarks to Gerrit, so
  you can take over the series of a colleague.
- The Gerrit counts are counts of threads, split into unresolved and resolved,
  as Gerrit shows them. Over ssh, which gives no state, they stay counts of
  comments.
- "File X of N" counts every file, a binary one included, and a line without
  a final newline says "No newline at end of right file.", as on Gerrit.
- A change is yours when its committer email is your `user.email`, no longer
  its author email. Once you rebase the series of a colleague, its changes are
  yours, and the agent no longer stages its remarks for Gerrit without a
  request.
- A patch set that Gerrit knows is called `Patchset N`, as Gerrit calls it.
- The word under the pointer lights after the pointer rests on it for 200 ms,
  and stays lit when the pointer leaves the code, so you can scroll to its
  other places, as in Gerrit. A click clears it.
- A tab is 8 columns wide by default, as in Gerrit and in the terminal. A
  width set in the preferences stays as it is.

### Fixed

- A Gerrit remark on a range marks the characters it covers, and its card
  stands under the last line of the range, as on Gerrit.
- `qreview migrate --from <old>` works again after the next version of `<old>`
  was dropped. The new commit follows the dropped one, which stays a patch set,
  as on Gerrit.

## [0.20.0]

### Added

- **Bundled color themes** — qreview carries 19 themes to pick in the
  preferences: colorblind and high contrast themes in light and dark,
  Solarized, GitHub, gruvbox, Catppuccin, One Light, Nord, Dracula, Tokyo
  Night, night, paper and gerrit-dark. A file of yours in
  `~/.config/qreview/themes/` replaces the bundled theme of the same name.
- **Color themes** — drop a CSS file of colors in `~/.config/qreview/themes/`
  and pick it in the preferences, beside light and dark. A theme starts from
  the light or the dark palette and replaces the colors it names. An edited
  theme shows when you reload the page. A file that qreview cannot read is
  left out, and the terminal says which line is wrong.
- **An agent in a devcontainer** — the server also listens on a socket in
  `.git/qreview/`, with a copy of its address, so an agent in a container
  that shares the project reaches the server on your machine with nothing
  to configure. The directory is private to you and goes away when the
  server stops.
- **`qreview stage <id>`** and **`qreview comment --gerrit`** — the agent
  words a remark for Gerrit and stages it. Only you send it, from the page.
- **Apply a comment of a reviewer** — a thread of Gerrit that waits now has
  an Apply button. The agent fixes what the thread asks for, wherever the
  same problem shows in the commit, and stages a reply that resolves the
  thread and names the other sites it fixed.
- **`gerrit.auth.command`** — a command of yours gives the authorization of
  the REST API of Gerrit: a token of OIDC, or an HTTP password. It runs at
  the first call to Gerrit, in the terminal of `qreview`, where it may ask
  you to log in. `examples/gerrit-auth-basic.sh` asks the HTTP password.
- **Remarks for a colleague go to Gerrit without a request** — on the
  change of a colleague, when the agent answers your remark with a remark
  for the author, it stages that remark for Gerrit. Its own review of
  such a change is staged too. You still read each remark and click Send.
- **The change of a colleague** — a change whose author email is not your
  `user.email` has no Fix this change, and Fix the series skips it. The
  export asks the agent for help with the review instead of a fix.
- **What became of a draft** — a remark sent to Gerrit shows as the
  thread of Gerrit once you publish it there, and says **deleted on
  Gerrit** when you delete it there, so you can stage it again. Its tag
  links to the change. Send says to push first when Gerrit does not hold
  the newest version of the change.
- **A draft of the agent names the agent** — the agent gives its name
  with `qreview wait --agent <name>`. When you send a remark or a reply
  that it wrote, its draft on Gerrit starts with `From <name>:`, so the
  author of the change knows who wrote it.
- **Review a change from its address** — `qreview https://review.example.com/c/myproject/+/12321`
  fetches the change from Gerrit and reviews it with no checkout, on the
  server of the worktree. Add a patch set number to the address to pick
  one.
- **Reply to a thread of Gerrit** — a reply stays in qreview, or goes out
  in the thread with For Gerrit, and can resolve it. The Done box of a
  thread of Gerrit stages a reply `Done` that resolves it. The agent
  answers with `qreview reply gerrit:<id>` and
  `qreview stage gerrit:<id> --resolve`.
- **Send to Gerrit** — send the remarks staged for Gerrit as drafts, from a
  dialog that lists each one. Only you see a draft until you publish it in
  Gerrit. Needs `gerrit.auth.command`.
- **Remarks for Gerrit** — check For Gerrit on a remark, on a version that
  Gerrit holds, to stage it for the author of the change. If the thread has
  replies, its newest reply goes out, so the agent can word the remark. A
  staged remark is not work for the agent: the export and the counts leave
  it out.
- **Threads of Gerrit** — with the REST API, a remark of Gerrit shows its
  replies under it, says whether it is resolved, and folds when it is. A
  remark on the left side stands under the line it speaks of.
- **To handle** — the list of comments is now the list of what is left to
  handle. It opens with the threads of reviewers on Gerrit that wait for an
  answer, and a click opens each one on its patch set. The open remarks
  follow. The done, sent and previous remarks wait behind one click. Each
  row of the series counts the threads of Gerrit apart, as `· 2 Gerrit`.
- **A thread of Gerrit that waits for you is work** — an unresolved thread
  whose newest comment is of somebody else counts on the series, on the
  files and in Fix, the export holds it with the name of each reviewer,
  and Ask agent works on it. Your own unresolved question waits for the
  author, and counts nowhere.
- **A configuration of the site** — `QREVIEW_SITE_CONFIG` names a file
  that a team shares, read before your own configuration. It can name the
  `gerrit.auth.command` of the whole team.
- **What the server waits on** — while a slow call runs, such as a query of
  Gerrit, a quiet chip in the top bar names it and how long it has waited.
  Click it, or the version, to open the Trace window: the lines of
  `qreview --trace`, live, without a restart.

### Changed

- **Delete and Clean keep the comments on disk** — a deleted comment moves
  to `deleted` in the file of its change, with when and how it went, for a
  restore by hand or a study of the reviews. The format of the file is now
  6: an older qreview refuses it.

### Fixed

- A preference that the configuration file would refuse is no longer saved.
  The save fails with the reason, and the file stays as it was, so the next
  start of qreview is not blocked.
- The bar over a merge follows the theme chosen in Preferences. It used to
  follow only the theme of the system, so it stayed dark on a light page.
- A save from Preferences no longer copies the settings of a repository into
  your own file. The panel now saves only what you changed, so a context or a
  view that one `.qreview.json` sets no longer reaches every other repository.
- `qreview wait --timeout 1` returns after a second, as it says. The server
  held each wait for half a minute, so the check that an agent runs to find
  a server took 30 seconds.

## [0.19.0]

### Added

- **Rendered AsciiDoc** — an AsciiDoc file opens rendered beside its diff too,
  with the same marks in the margin, colored source blocks, and the images of
  the tree. Raw HTML in the file is cleaned on the server: nothing in it runs.
- **Rendered Markdown** — a Show rendered button on a Markdown file opens the
  rendered page in a pane beside the diff. The pane and the diff follow each
  other as either one scrolls. The pane marks in its margin the blocks that
  the change touches, and shows the images of the tree. Beside the pane, the
  diff wraps its long lines. The file renders only when you ask for it.
- **Mermaid diagrams** — a Mermaid block of a rendered Markdown or AsciiDoc
  file shows as its diagram. Each diagram is drawn in a sandboxed frame that
  can reach nothing. A diagram that Mermaid cannot read leaves its code, with
  the error under it.

### Fixed

- The Delete and Cancel buttons of the Clean dialog no longer run into each
  other and into the line of keys.
- The list of comments follows the series pane: the newest change at the top.
  A click on a remark of another change no longer moves that change to the
  top, under the pointer. The list scrolls to the open change instead.

## [0.18.0]

### Added

- **Rebase marks** — between two patch sets on two bases, the lines that came
  with the rebase are painted apart, in the colours of Gerrit: lavender for an
  added line, pale yellow for a removed one.

### Changed

- Between two patch sets on two bases, the file list leaves out a file whose
  differences all came with the rebase, and the line counts leave out what the
  rebase brought. Gerrit does the same.
- `qreview wait` has no time limit by default, so an agent that waits for you
  spends no tokens to wake up every 10 minutes. `--timeout` still sets one.

### Fixed

- A thread asked with Save and ask, or from another page, no longer offers
  Ask agent while the agent answers it.
- A reload, Back or Forward on a file that only an older patch set has comes
  back to that file. It used to open the commit message, or to say that the
  file is not in the change.
- A click on a remark in the pane puts the cursor on the line where the diff
  shows the remark. A remark of the patch set read against used to land on the
  line with the same number in the right column.
- A click on a remark in the pane opens the patch set that the remark was
  written on, when the version on the screen does not show it. A remark on a
  file that a later patch set dropped used to say that the file is not in the
  change.

## [0.17.0]

### Added

- **Blame** — `b`, or the Blame button, shows who wrote each line of the left
  side of the diff, the way Gerrit does. A tooltip shows the commit. A click
  on a line that a change of the series wrote opens that change at that line.
  A click on a line of a commit that Gerrit holds opens its change on Gerrit.
  These lines are links, so they open in a new tab too. A line that opens
  nothing is grey.
- **More of the Gerrit keys** — `X` opens every folded line of the file, or
  folds them back. `N` and `P` go to the next or the previous thread of the
  file, and open its lines if they are folded. `e` unfolds every done thread
  of the file, and `E` folds them all. `m` switches between the unified and
  the side by side views. `r` marks the change read, or unread. `.` puts the
  cursor on the code on the screen, after a scroll with the mouse.

### Fixed

- The top bar no longer misses an agent that connects or leaves while the
  page loads or reads comments. It kept the old state for up to 30 seconds.
- The cursor now shows on a line that you open above the bar of common lines,
  and the page scrolls to it. Before, a click in the comment list on a thread
  there did nothing.
- A click in the comment list on a thread outside every hunk now opens the
  folded lines and goes to the thread. Before, it did nothing.
- A request that fails because the server stopped no longer shows a bare
  `Failed to fetch` beside the banner that says the server stopped.

## [0.16.0]

### Added

- **Fix the series** — a second Fix button, and the `A` key, ask the agent
  to deal with the open threads of every change of the series at once.

### Fixed

- Remarks written in the Reply box of a Gerrit 3 change now show at the top
  of the commit message. They were not shown at all.
- **The top bar stays on one line** in a narrow window. The chip that says
  what the agent does is cut short, and no button breaks its label in two.

## [0.15.1]

### Changed

- A remark or a reply that the agent answered has no Edit button any more,
  and such a reply has no Delete button. Write a reply to say more. Delete on
  the remark still deletes the whole thread.

### Fixed

- A Gerrit remark on a line of the commit message now shows on that line,
  not at the top of the message.

## [0.15.0]

### Added

- **Author and line counts of a change** — the series pane and the change
  bar show the author of each change and the lines that it adds and removes.
- **IOP grammar** — `.iop` files get their colors from an IOP grammar, not
  from the D grammar. If `.qreview.json` or `~/.config/qreview/config.json`
  maps `iop` to `d`, the file keeps D: remove that entry.

## [0.14.0]

### Added

- **Agent status** — the top bar of the page and the terminal of the server
  say when the agent is connected. When it disconnects, the terminal says
  so, and the browser sends a notification.
- **Agent gone in the page** — when the agent stops listening, the page says
  so, and asks you to have it run `qreview wait` again.
- **What the agent does** — the top bar names the change that the agent
  fixes, or the remark that it answers. A click opens it.
- **The page in the terminal** — the server says when the review page opens
  and when it closes, with the URL to open it again.
- **Stopped server in the page** — when the server stops, the page closes its
  tab, or says that the server stopped where the browser does not let a page
  close its tab.
- **State on the tab** — a dot on the icon of the tab says whether the agent
  listens, works, or left, and whether the server stopped. The title of a
  tab whose server stopped starts with ⏹.
- **Status line** — on a terminal, the server keeps one line under its
  messages that says whether the page is open, and whether the agent is
  connected, works on a change, or left.

### Changed

- `qreview wait` waits for a server to start, and attaches again when the
  server restarts, where it used to fail at once.

### Fixed

- The page and the terminal say that the agent disconnected 5 seconds after
  its `qreview wait` stops, where they used to wait two minutes.
- Two worktrees of one clone can each run `qreview` at the same time. The
  second one used to find the server of the first one and stop. The
  worktrees still share their remarks.

## [0.13.0]

### Added

- **Conversation with an agent** — an agent that works on the series in a
  terminal writes into the review: `qreview comment`, `qreview reply` and
  `qreview wait`. A remark opens a thread, with replies and a Done box as in
  Gerrit. A done thread is grey and folded. The agent answers a thread when
  you ask it: **Ask agent**, or **Save and ask** (Ctrl+Shift+Enter). A
  question of the agent marks its thread, its change and the tab title.
- **Fix, migrate and Clean** — after an amend, `qreview migrate --from
  <old sha>` declares the new version, with no need for a `Change-Id`, and
  moves every thread to its new line. The old version still shows each
  thread where it stood, with a link to where it went. **Fix** (or `a`) asks
  the agent to deal with the open threads of a change, behind a dialog.
  **Clean** deletes the done threads, with an Undo.
- **A fix shows once** — while the agent works on a fix, the page says
  **Agent working…** and shows the whole fix when the agent is done, rather
  than reloading at every step. A remark, a reply or an edit you are typing
  is kept, and follows its line to the new version. When a fix ends, or
  the agent answers, while you look elsewhere, the browser notifies you.
  The tab title shows ⏳ while the agent works, then a turning ◑ until you
  come back, or until you answer the questions the agent left.
- **`qreview skill`** — prints the procedure that an agent follows, from the
  binary itself. The skill in `skills/qreview` only runs it, so the skill and
  the binary are always the same release.

## [0.12.5]

### Fixed

- A changed `/**` lost its `/*` in Firefox when the code font had
  ligatures, such as JetBrains Mono. The diff now draws the code without
  ligatures.

## [0.12.4]

### Fixed

- A remark of the session shows again when its version is the one read
  against. It stands in the left column, on its own line. It showed only when
  its version was on the right.

## [0.12.3]

### Fixed

- A remark posted on Gerrit shows only on the patch set it was posted on. Read
  against that patch set, it stands on its line in the left column instead of
  "no line here".

## [0.12.2]

### Changed

- A file grown past 2000 rows on screen is read without its syntax colors,
  which is what lets a whole gap open at once. The bar says so, and folding
  the context back brings the colors straight back.

### Fixed

- **Opening a whole gap of context works again** — the button that opens every
  line a diff left out refused any run longer than 2000 lines, and said
  nothing at all. It opens a gap of any length now, and a run the server
  refuses is reported instead of being swallowed.

## [0.12.1]

### Changed

- **A resolved base is never thrown away.** A base further than
  `series.maxCommits` used to be called wrong, and the guess took over with
  less to go on. The first batch now loads that many commits of it and stops
  on a card that says how far the base is, with a **Load the rest (N)**
  button next to **Load up to 5 older**.
- **The boundary card names the next commit**, with its short hash and its
  subject, and its button reads **Load up to 5 older**. The walk can meet a
  boundary before it reaches the count, so the label no longer promises one.
  The number now follows `series.batchSize`.

### Fixed

- The series was computed from the wrong branch on a feature branch. The base
  came from `.gerrit-branch`, which names the integration branch. A new rule
  asks Gerrit which branch the change is on. It runs under the local rules,
  and only when they answer nothing or answer further than
  `series.maxCommits`.
- Gerrit answered nothing for a change pushed to a feature branch. The query
  filtered on the branch that `.gerrit-branch` names, which is the
  integration branch, not the branch the change was pushed to. The query now
  asks by `Change-Id` and project alone, and the branch shown comes from the
  answer.
- A series written by somebody else ended at its first commit. The guess
  compared each author against `user.email`. It now compares against the
  author of the head of the series.
- The series loaded one commit per click on a branch that is pushed. The
  guess ended at any commit a remote-tracking ref reached, and the branch
  pushed for review reaches every commit of the series. A ref that reaches
  the head of the series is now ignored, and the two soft signals end the
  first batch only, which is what the design always said.
- A selection of the code broke when the pointer crossed it. Lighting a word
  splits the line into other spans, and the browser paints a selection from
  the spans it was made on. The word gives way while a selection stands.

## [0.12.0]

### Added

- **Back and forward walk the review** — the address bar carries the change,
  the file and the version being read, so the browser holds a history of
  where you have been. A reload comes back to the place you left, and a link
  to it opens there.
- **The bases of a merge are in the base selector** — the auto-merge, which
  stays the default, and one line for each parent, beside the patch sets.
  Gerrit keeps them in that same place, because all of them answer one
  question: what is this version read against.

### Changed

- A merge is a change of the series now, and `Review the merge` is gone from
  the boundary card. The walk loads the merge and stops under it, so the
  merge opens from the list like every other change, with its files and its
  file counter. The card under it reads `under the merge <sha>`, and `Load 5
  older` still follows the first parent: nothing crosses a merge on its own.

## [0.11.0]

### Changed

- The release file is now `qreview-linux-x86_64.gz`, not `.xz`. `gzip` is on
  every machine, while `xz` often needs an extra package. Unpack it with
  `gzip -d qreview-linux-x86_64.gz`.

## [0.10.0]

### Added

- **A trace mode** — `--trace`, or `QREVIEW_TRACE=1`, prints on standard
  error what every piece of work costs: each child process, git, `ssh` to
  Gerrit and `curl` alike, each highlight pass, each diff parse, and each
  request with the status it answered.

### Changed

- qreview is much faster on a large repository. The file list of a change is
  read with one git call instead of two and is kept for the run, the two
  sides of a diff are highlighted at the same time, a file is highlighted
  only as far as its hunks reach, the tags are read once per walk instead of
  once per commit, and a commit named by its hash is read once per run. A
  file that took 2.7 s to open now takes 0.6 s, and 0.03 s the second time.
- The start asks Gerrit about the whole series in one query instead of one
  per change. A round trip to the server is what a query costs, so a series
  of five changes spent five of them before the browser opened.
- qreview now prints the address and nothing else at start. The series and
  the files of every change moved behind `-v, --verbose`. That listing cost
  one diff per change, which was most of the time a start took.
- The server reads the file list of the other changes of the series while
  you read the first one, so opening the next change is instant instead of
  a second of rename and copy detection. It only reads while nothing is
  being answered, so it never takes the git a click is waiting on.
- The page title now opens with `qreview`, before the repository and the
  subject of the change: `qreview · myproject · net: retry the read`. A tab
  is the tool at a glance, and still says which review it holds.

## [0.9.0]

### Added

- **Ctrl+S saves a comment** — the box already answered to Ctrl+Enter. It now
  takes the key Gerrit uses too, and holds the browser's own save back.
- **The word under the pointer** — hovering a name lights it up wherever else
  it stands in the file, so a variable is followed without a search and
  without a click. Whole words only: `fd` is not the `fd` of `fdesc`.
- **The tab names the review** — the page title carries the name of the
  repository and the subject of the change being read, so one window per
  review is easy to find again.
- **A refresh button** — reads the repository again, so a commit amended or
  added while the page is open joins the series without a restart. The reader
  stays on the change and the file that were on the screen.

### Changed

- The export marks the lines a comment covers with a `>` at the left edge of
  the excerpt, and says so once at the top. A reader that does not count
  gave every line of the excerpt the same weight, and a remark on one line
  was applied to its neighbour.
- The button a selection offers, and the box it opens, say when the
  selection opens or closes inside a line: `Comment on part of 2 lines`, `A
  remark about a part of lines 6 to 7`. Whole lines, picked with the mouse
  or with `v`, read as before.

### Fixed

- A comment on a part of a line reaches the export as one. It used to export
  as its whole lines, so a remark on the last sentence of a paragraph read as
  a remark on the two lines it stood on (#8). The heading now quotes the
  text: `` on `for (;;)` `` on one line, `` from `…` to `…` `` over several,
  and `` on the second `%d` `` when the line holds the text more than once.
- A selection that opens or closes inside a line stays what you selected
  once the button appears. The range was painted under the live selection,
  which replaced the text it was anchored on, and the browser spread it to
  the whole lines.

## [0.8.0]

### Added

- **A change with no `Change-Id` finds its earlier versions too.** The key of
  such a change follows the sha, so an amend used to leave the round before it
  under a name nothing claimed, and the review with it. Git still has that
  commit — an amend stops pointing at it, and the reflog keeps the pointer —
  so qreview reads the reflog and links it: the version becomes a patch set
  and its remarks come back, read only, under the version they belong to.
  Nothing in the store is moved.

### Changed

- The diff shows the remarks of the version on the screen and no others. A
  remark of another version speaks of code that is not there; open the patch
  set it was written on and it is on its line. The pane lists them all, as
  before.
- A previous remark names the patch set it belongs to as well as the sha. A
  sha alone is a needle in a reflog.

### Fixed

- A change opens on its newest version again. Reading patch set 4 of one
  change and opening another landed on patch set 4 of that one, which is not
  the same work and is rarely what anybody wants. The number of a patch set
  means nothing across changes.
- The commit under review is the last version in the picker again. A version
  the server never saw was numbered after the newest and landed at the end, so
  a change opened on an old version whenever a remark had been written on one
  before it was pushed. The list follows the order the versions were written,
  and the one being reviewed is last.
- A version Gerrit never saw is called **Local** rather than given a patch set
  number of its own. That number meant nothing to anybody reading the same
  change on the server.
- A version that is only on the server says when it was pushed. It showed no
  date at all.
- Each version in the picker says whether the server knows it: `Patch set 3`
  when it does, `Local` when it does not. A version whose commit is not in
  this clone still says `· not fetched`.

## [0.7.0]

### Changed

- A previous remark cannot be edited or deleted. The round it belongs to is
  over, and a record that can be rewritten is not a record.
- A remark is **current** when it was written on the sha the change carries
  now, and **previous** when it was not. Only the current ones are counted and
  exported. The word *answered* is gone: the tool no longer guesses whether
  work was done, it says which version a remark belongs to, which is a fact.
- In the pane, each group of previous remarks is headed by the version it was
  written on: the short sha and the subject that version carried, cut to fit.
  A change reviewed over several rounds shows one group per round, newest
  first.
- A remark stands where it speaks, the way Gerrit puts one there. On its line;
  and when this version has no such line, before the first line of the file it
  was written on, inside the code; and when the change no longer touches that
  file, before the first line of the commit message. The band above the diff
  is gone, with the flat panel it held: it took the top of every screen, on
  every file, whether it held anything or not. The remarks Gerrit holds fall
  back the same way.
- The patch set you are reading follows you to the next change. Picking patch
  set 1 on one change and opening another used to land on the newest version
  of it, and the number had to be picked again on every change.
- The export and every count hold the remarks of the version under review and
  no others. A round before this one left remarks you have already dealt with,
  and an agent reading them again redoes work that is done. The export says
  how many it left out, and the interface still shows them all: on their line,
  grey and naming their version, and in the pane under the version they were
  written on.

### Fixed

- `--prev` says when the commit you named belongs to no change of the series.
  It is placed by its `Change-Id`, and a series rewritten commit by commit
  carries new ones, so the commit belonged to nothing and was dropped without
  a word.

### Removed

- **Comment on the change** is gone. Gerrit has one and nobody uses it: you
  cannot reply to it. The convention is to write on the commit message
  instead, which is a file like any other, takes replies, and is what a
  session reads first. The button says *Comment on the change* when the commit
  message is the file you are on. The remarks the old scope left are read as
  before, and shown on the commit message.

## [0.6.0]

### Added

- **A logo** — a lowercase q whose stroke is a diff, red above and green
  below. It is the favicon, so a qreview tab is one glance away among twenty
  others, and it sits beside the name in the top bar.
- **A comment on the left side** — click a number of the left column, in
  either view, and the remark speaks of the version before the change. A
  deleted line takes one this way. The remark is anchored on the base, so it
  follows that line across patch sets, and the export says
  `(before the change)` after the place it names.
- **Review what is not committed** — the tracked changes still in the working
  tree stand at the top of the series, as one more change to read and write
  remarks on. Staged or not, both. `--no-worktree` turns it off.
- **The commit under the version** — hover the version in the top bar, and it
  says which commit the binary was built from. `qreview --version` says the
  same. One release names a hundred commits, and a bug report needs the one
  that is running.
- **The Gerrit comments** — the remarks already posted on the server are shown
  beside your own, on the line they speak of, with the name of whoever wrote
  them. Read only: qreview posts nothing, replies to nothing and votes on
  nothing.
- **The second round** — read a series, have the work corrected, read it
  again. qreview offers the version you reviewed as a patch set, without
  `--prev`, and lists apart the remarks the correction has answered, with one
  action that drops them all. A version that is not the newest is read only.

### Changed

- The comment store is format 3. A comment now records the commit it was
  written against, which is what the second round reads. A store written by
  an older qreview is read as it is; its comments name no version and take no
  part in that.

### Fixed

- A file opened while its change was still loading is no longer taken back.
  The change opened on its first file when the list landed, a moment after
  the reader had picked another one, and the click was lost.

## [0.5.4]

### Fixed

- Copying code copies the code. The bar between two hunks no longer lands in
  the clipboard, a line of the side by side view is copied once rather than
  once per column, and the button a selection offers stands at the edge of
  the pane rather than under the pointer, where it took the right click that
  was meant for the selection.

## [0.5.3]

### Fixed

- `cargo xtask release` prints the line that pushes the tag it just wrote.
  `git push --follow-tags` carries a tag only beside a branch it is already
  pushing, so a tag cut after the branch went up reached nobody and no
  release was ever built.

## [0.5.2]

### Changed

- qreview lives on GitHub now, at `Intersec/qreview`. One command installs
  the newest build, with no account and no token, and the version check asks
  the same place by default. `{ "update": { "url": "" } }` turns it off.

## [0.5.1]

### Added

- **qreview says when a newer release is out**, beside the version it runs.
  It ships with no address to ask: name one in `update.url` of the
  configuration, pointing at a releases API that answers with `tag_name`.
  The check runs once per run and a failure to reach it says nothing.

### Changed

- The install steps in the README start on the releases page, where the
  reader is signed in already: download the file, unpack it, put it on the
  PATH. The link they held before sent `curl` to a sign-in page, and the
  sign-in page into `xz`.
- The file of a release is `qreview-linux-x86_64.xz`, with no version in the
  name. One link now holds the newest build, and the install steps name no
  version either. The release page and `qreview --version` say which one it
  is.

### Fixed

- Pressing `c` no longer writes a `c` in the comment it opens. Every key the
  interface answers to is now kept out of the text under it.

## [0.5.0]

### Added

- **The counts of what the session holds.** The two copy buttons say how
  many remarks they would copy, every change of the series says how many it
  carries, and every file of a change says the same. They come from one
  answer, so no two of them disagree, and they are right the moment a remark
  is written.
- **A pane that lists the remarks**, at the foot of the series. The change
  being read comes first, the rest follow in the order of the export, and
  each row names the place and the first line of the remark. A click opens
  the file and puts the keyboard on the line. It folds away, and it is not
  there at all until something is written.
- **The panes can be resized.** Drag the bar between the series and the
  code, or the one between the series and the list of comments. Each pane
  stops while its title is still on the screen, and the browser remembers
  the sizes. The arrow keys move a bar too, once it has the keyboard.

### Fixed

- A comment on one of the first lines of a file is found again instead of
  being listed as unanchored. The place was scored against the middle of the
  lines around it, and a line near the top of a file has fewer lines above
  it than that.
- A comment box takes the keyboard when it opens, so you can type at once. A
  box that comes back with an unfinished remark does not: you opened a file,
  not that box.
- The list of comments keeps its place on a short window. It was squeezed to
  its title, and the series above it kept all the room.
- Pushing a release no longer starts two pipelines on the same commit, one
  for the branch and one for the tag.

## [0.4.3]

### Added

- **A comment on a range.** Select the code with the mouse, over several
  lines or over a part of one, and the selection offers to become a comment.
  The keyboard does it too: `v` starts a range on the line it is on, `j` and
  `k` grow it, `c` writes on it. The range is drawn on the code, and it
  follows its first line into the next patch set.
- **What you type is kept as you type it.** A remark you have not saved
  survives opening another file, another change, and a reload: it comes back
  in its box, on the line it was written on. Cancel drops it.

### Changed

- The export orders the comments the way the code reads: the commits from
  the oldest, the files of a commit in alphabetic order with the commit
  message first, and the remarks of a file from top to bottom. It followed
  the order the remarks were written before.

### Fixed

- A click on a line puts the keyboard on it, so `c` writes there. The
  keyboard stayed where it was, and the remark opened on another line.

## [0.4.2]

### Added

- **The Change-Id opens the change on Gerrit**, when the remote names a
  server.
- **A read that takes a moment says so.** The file list and the diff each
  carry a spinner while they are being read, so a slow repository no longer
  looks like a frozen one. It appears only when the wait is long enough to
  notice.

### Changed

- The README opens with how to install qreview, and the link it names always
  holds the latest release.
- A release now carries `qreview-<tag>-linux-x86_64.xz` rather than the bare
  binary: 2.5M instead of 6.4M. Unpack it with
  `curl -L <link> | xz -d > ~/.local/bin/qreview`.

### Fixed

- The Change-Id in the change bar is shown whole. It was cut short while the
  bar had room for it.
- The `/` key reaches the file filter. It moved nowhere before, and the box
  it moves to now says that the keyboard is in it. A change with more than
  one file always offers the box.

## [0.4.1]

### Fixed

- Pushing a tag releases it. The tag is annotated, so `git push
  --follow-tags` carries it, and the pipeline that starts publishes the
  static Linux x86-64 binary through the GitLab server of the project, with
  no other host in the path.

## [0.4.0]

### Added

- **The commit message is a file of the change.** It is first in the list,
  under the name Gerrit gives it, and a comment sits on a line of it like a
  comment on any other file. Against another patch set the two messages are
  diffed, which is where an amend of the subject shows.
- **A static Linux x86-64 binary on every tag.** The pipeline builds it,
  attaches it to the release with the notes of that version, and publishes
  nothing when the gate is red.

### Fixed

- Opening a file right after changing the version, or a setting, no longer
  falls back to the first file of the change.

## [0.3.1]

### Fixed

- A comment box stays open when the diff loads again. Changing the context
  while writing used to take the box and the text away.
- A setting that only the browser reads no longer makes the diff load again.
  Choosing side by side, wrapping, a tab width, a font size or a theme now
  changes what is on the screen without a round trip.

## [0.3.0]

### Added

- **Two selectors for the versions of a change** — what to read against, an
  arrow, and what to read, each option carrying the number, the commit and
  the date.
- **A preferences panel** — context, diff view, theme, wrapping, whitespace,
  syntax colours, tab width and font size, behind the gear or the comma key.
  It writes `~/.config/qreview/config.json`, so the next run starts the way
  you left it and the command line reads the same file.
- **The keys Gerrit uses** — `j` and `k` walk the lines, `n` and `p` the
  hunks, `]` and `[` the files, `J` and `K` the changes, `c` writes on the
  line the keyboard is on, `u` shows or hides the series, and `?` lists them
  all. The diff carries a cursor for them to move.
- **A theme you choose** — light, dark, or whatever the system says.

### Changed

- **A comment stands alone** — no author, no draft, no reply. All three are
  for a conversation with a reviewer, and a review of your own series before
  the push has none: you write a remark, you correct the code, you delete the
  remark.
- **The context bar** carries the count and two short steps stacked beside
  it: one opens the lines under the code above, the other the lines over the
  code below.
- **Ten lines of context**, not the three git gives. Three is too few to
  judge a change, and the panel sets it.
- **The export says what it is** — the project, the branch, the commit and
  the patch set, then a plain request to address the comments, then the
  comments numbered so an answer can name one.

### Fixed

- **The file bar and the band above the diff** span the pane again. Only the
  code scrolls sideways.
- **A comment on a context line** is drawn once in the side by side view, not
  once per column, and a box left open no longer follows you to the next
  file.
- **Opening the context** puts the lines where they belong: the short step at
  the top of a gap lands above the bar, the one at the bottom below it, and
  both take a comment.
- **A doc comment stays on its line.** `comment.block.documentation` reached
  the page as a class the interface framework also owns, which set
  `display: block` and broke every doc comment in two. Every syntax class is
  prefixed now.
- **A series that carries the same `Change-Id` twice** no longer opens both
  changes at once or shares one review between them.
- **Comparing two versions** lists the files the change touches, not the
  hundred a rebase moved between them.
- **The file list** no longer waits for Gerrit, and an answer that arrives
  after you have moved on is dropped instead of shown as an error.

### Removed

- **The draft mark, the author name and replies** left with resolving, for
  the same reason: nobody else reads this review.

## [0.2.0]

### Added

- **Know where you are** — a bar above the diff carries the subject of the
  change, its commit, and which file of the change is open, with Prev and
  Next beside it.
- **Open the context between two hunks** — a bar says how many lines it hides
  and opens them, whole or ten at a time. A diff carries what changed and
  three lines around it, and the rest is one click away.
- **Files grouped by directory** — the directory is said once and the files
  under it carry their name alone, so a change of forty files stays readable
  in a narrow pane.
- **Ignore whitespace** — a switch above the diff leaves out the lines that
  differ only by spacing.
- **Mark a change read** — a box beside each change of the series, kept
  between sessions. It says nothing about the comments: a change can be read
  and still carry remarks.

### Changed

- **The diff reads like Gerrit** — dense monospace rows, the pale line and
  the stronger word inside it, and a line-number gutter left plain. Both
  themes follow the Gerrit palette.
- **The window belongs to the code** — the comments pane is gone and the two
  left panes are one. A comment about the file or the change now sits above
  the diff, where it is written. The code went from about half the window to
  five sixths of it, and `[` hides the sidebar as well.

### Fixed

- **Copy the series** said the series held nothing. It trusted a comment
  count taken when the session opened, so a comment written a minute later
  was invisible to it.
- **The date of a commit** is the same on every machine. One git writes
  `+00:00` for UTC and another writes `Z`, so the tool reads a count of
  seconds and formats it itself.
- **Load 5 older** did nothing at the base of a series, and nothing at a
  merge. The base is where the first batch stopped, not a wall, and a merge
  now joins the list, where it is reviewable, while the walk goes on down the
  first parent.
- **The side by side view** — the two gutters took a quarter of the pane
  each, so the code started in the middle of the window, and no line was
  green or red. A comment now sits under the side it was written on rather
  than across both.

### Removed

- **Resolving a thread** — it is a conversation with a reviewer, and a review
  of your own series before the push has none. Correct the code and delete
  the remark.

## [0.1.0]

### Added

- **Comments that survive an amend** — write on a line, on a file, or on the
  change, answer in a thread, and resolve it. Comments are keyed by the
  `Change-Id`, so amending the commit keeps them.
- **Export for a session** — two buttons put the review in the clipboard as
  Markdown, code first and comment after, and `qreview export` prints the
  same text.
- **Custom file types** — a repository declares its own extensions in
  `.qreview.json` and every reader gets the colours with no setup. A grammar
  file dropped in the configuration directory adds a language.
- **Gerrit patch sets** — on a repository with a Gerrit remote, the versions
  already pushed are listed with the numbers the server gave them, and one is
  fetched only when you open it. `--no-gerrit` skips the question.
- **Local review of a Git series** — `qreview` reads the repository, opens a
  browser, and shows the series one change at a time, with the files of the
  change and a diff you can read unified or side by side.
- **Merge review** — a merge is read against the auto-merge, so the diff is
  the conflict resolution and not the whole branch the merge brought in. The
  two parents stay one click away.
- **Patch sets** — read any version of a change against any other. Name an
  older commit with `--prev`, and a comment written on one version is found
  again in the next, or listed apart when its line is gone.
- **Load 5 older** — the start of a series is often impossible to compute, so
  the walk stops at a boundary that says why, and going further back is one
  click. A merge, a tag, the base, and a guessed start each say what they are.

## [0.0.0] — unreleased

The project starts. Nothing is released yet. See
[`roadmap/plan.md`](./roadmap/plan.md) for the work order.
