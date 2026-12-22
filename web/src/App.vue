<script setup lang="ts">
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  onUpdated,
  provide,
  ref,
  watch,
} from 'vue';
import { format, parse, same, type Place } from '@/place';
import { storeToRefs } from 'pinia';
import { questions, turnMark } from './notify';
import ChangeBar from './components/ChangeBar.vue';
import DiffView from './components/DiffView.vue';
import CleanDialog from './components/CleanDialog.vue';
import TraceDialog from './components/TraceDialog.vue';
import { api } from './api/client';
import FixDialog from './components/FixDialog.vue';
import SendDialog from './components/SendDialog.vue';
import PreferencesDialog from './components/PreferencesDialog.vue';
import ShortcutHelp from './components/ShortcutHelp.vue';
import LoadingVeil from './components/LoadingVeil.vue';
import MergeBar from './components/MergeBar.vue';
import PaneSplit from './components/PaneSplit.vue';
import AgentPane from './components/AgentPane.vue';
import PatchSetBar from './components/PatchSetBar.vue';
import ChangeInfo from './components/ChangeInfo.vue';
import SidePane from './components/SidePane.vue';
import CommentsTab from './components/gerrit-like/CommentsTab.vue';
import CommitMessage from './components/gerrit-like/CommitMessage.vue';
import FileHeader from './components/gerrit-like/FileHeader.vue';
import FilePane from './components/gerrit-like/FilePane.vue';
import FileTable from './components/gerrit-like/FileTable.vue';
import RelationChain from './components/gerrit-like/RelationChain.vue';
import { useReview, type Remark } from './stores/review';
import { THREADS } from './diff/threads';
import { readable } from './diff/paths';
import { any as anyDraft } from './diff/drafts';
import { sendPath, splitHanded } from './send';
import { describe as describeTask } from './activity';
import { show as showSignal, signalOf } from './favicon';
import { applyTheme } from './colors';
import { NARROW, UNIFIED_ONLY, useMedia } from './screen';
import type { Anchor, Comment, Waiting } from './api/types';
import type { BlameLine } from './diff/blame';

const review = useReview();
const {
  series,
  changeKey,
  files,
  filePath,
  diff,
  error,
  busy,
  loadingFiles,
  loadingDiff,
  written,
  gerritThreads,
  total,
  countOf,
  listedCount,
  openGerrit,
  gerritWaiting,
  gerritReading,
  batchSize,
  inFile,
  postedInFile,
  release,
  version,
  build,
  readingOlder,
  currentSha,
  onMerge,
  mergeList,
  split,
  gerritLike,
  fileView,
  wrap,
  blameLines,
  blameBusy,
  config,
  patchSets,
  patchSet,
  against,
  gerrit,
  place,
  blockedThreads,
  blockedChanges,
  blockedFiles,
  agent,
  agentLeft,
  process,
  task,
  working,
  stopped,
  asking,
  draftsMoved,
  openHere,
  doneHere,
  waitingHere,
  openSeries,
  stagedHere,
  stagedSeries,
  gerritStatus,
} = storeToRefs(review);

/// The server stopped, and the reader still holds unsaved remarks. The tab
/// then stays, so the reader can copy them.
const unsaved = ref(false);

// A browser lets a page close only a tab that a script opened, or a tab
// with one entry in its history. When it refuses, the banner says it.
watch(stopped, (now) => {
  if (now) {
    unsaved.value = anyDraft();
    if (!unsaved.value) {
      window.close();
    }
  }
});

function subjectOf(key: string): string | undefined {
  return series.value?.changes.find((c) => c.key === key)?.subject;
}

/// What the agent does, as the top bar names it.
const activity = computed(() =>
  task.value
    ? describeTask(task.value, subjectOf, (key, id) =>
        written.value.find((c) => c.key === key)?.comments.find((c) => c.id === id),
      )
    : null,
);

/// Open what the agent works on: the thread it answers, or the change it
/// fixes. A fix of the series names no change, and opens nothing.
async function openTask() {
  const now = task.value;
  if (!now?.key) {
    return;
  }
  const remark = now.id
    ? written.value.find((c) => c.key === now.key)?.comments.find((c) => c.id === now.id)
    : undefined;
  if (remark) {
    await goToComment(now.key, remark);
  } else if (now.key !== changeKey.value) {
    await goToChange(now.key);
  }
}

/// Why the agent takes no fix now, as both Fix buttons say it.
const noFix = computed(() =>
  working.value
    ? 'The agent is fixing. The page catches up when it is done'
    : agent.value
      ? null
      : agentLeft.value
        ? 'The agent left: ask it to run qreview wait again'
        : 'No agent listens: run qreview wait',
);

/// The dialog of Fix is open, on the change or on the series.
const fixing = ref<'change' | 'series' | null>(null);

function openFix(scope: 'change' | 'series') {
  const target = scope === 'series' || changeKey.value !== null;
  if (agent.value && !working.value && target) {
    fixing.value = scope;
  }
}

async function sendFix() {
  const scope = fixing.value;
  fixing.value = null;
  if (scope) {
    await review.askFix(scope);
  }
}

/// The dialog of Send: the scope it sends, the remarks Gerrit refused at
/// the last send, and whether one runs.
/// `handed`: the remarks the agent holds, to hand again if it missed them.
const sending = ref<'change' | 'series' | 'handed' | null>(null);
const sendFailed = ref(new Map<string, string>());
const sendBusy = ref(false);

function openSend(scope: 'change' | 'series' | 'handed') {
  sendFailed.value = new Map();
  sending.value = scope;
}

async function sendToGerrit() {
  const scope = sending.value;
  if (!scope) {
    return;
  }
  sendBusy.value = true;
  const out = await review.sendDrafts(sendList.value, scope === 'handed');
  sendBusy.value = false;
  sendFailed.value = new Map((out?.failed ?? []).map((f) => [f.id, f.error]));
  // What left is gone from the list. What Gerrit refused stays, with why.
  if (out && out.failed.length === 0) {
    sending.value = null;
  }
}

/// Which way Send goes: REST, the agent, or nowhere.
const sendGoes = computed(() => sendPath(gerritStatus.value, agent.value));

/// Why Send cannot send, for its title.
const noSend = computed(() =>
  sendGoes.value !== 'none'
    ? null
    : (gerritStatus.value?.reason ?? 'Gerrit takes no draft from this run'),
);

/// How Send goes, for the title of its buttons.
const sendHow = computed(() =>
  sendGoes.value === 'agent' ? ', through the agent and its Gerrit tools' : '',
);

/// The remarks the agent holds and has not reported, and why Gerrit
/// refused the others.
const handedPending = computed(
  () =>
    new Set((gerritStatus.value?.handed ?? []).filter((h) => h.error === null).map((h) => h.id)),
);

/// What Send hands out: not what the agent holds, which it is sending.
const seriesSend = computed(() => splitHanded(stagedSeries.value, handedPending.value));
const hereSend = computed(() => splitHanded(stagedHere.value, handedPending.value));

/// The remarks the open dialog lists and sends.
const sendList = computed(() =>
  sending.value === 'handed'
    ? seriesSend.value.withAgent
    : sending.value === 'series'
      ? seriesSend.value.toSend
      : hereSend.value.toSend,
);
const sendErrors = computed(
  () =>
    new Map([
      ...(gerritStatus.value?.handed ?? [])
        .filter((h) => h.error !== null)
        .map((h): [string, string] => [h.id, h.error!]),
      ...sendFailed.value,
    ]),
);

async function jumpTo(thread: { key: string; comment: Comment }) {
  fixing.value = null;
  await goToComment(thread.key, thread.comment);
}

/// Clean waits a moment before it deletes, because nothing brings a
/// deleted thread back. The notice holds the Undo.
const UNDO_FOR = 3000;
const cleaning = ref<{ count: number; timer: ReturnType<typeof setTimeout> } | null>(null);

/// The dialog that asks before Clean, which a click only opens.
const confirmingClean = ref(false);

function startClean() {
  confirmingClean.value = false;
  if (cleaning.value || doneHere.value.length === 0) {
    return;
  }
  const timer = setTimeout(() => {
    cleaning.value = null;
    void review.clean();
  }, UNDO_FOR);
  cleaning.value = { count: doneHere.value.length, timer };
}

function undoClean() {
  if (cleaning.value) {
    clearTimeout(cleaning.value.timer);
    cleaning.value = null;
  }
}

provide(THREADS, {
  repliesOf: review.repliesOf,
  postedRepliesOf: review.postedRepliesOf,
  replyOnGerrit: review.replyOnGerrit,
  askGerrit: review.askGerrit,
  applyGerrit: review.applyGerrit,
  canApply: computed(() => agent.value && !working.value),
  setGerritDone: review.setGerritDone,
  remove: review.deleteComment,
  sentState: (comment: Comment) => review.sentState(changeKey.value ?? '', comment),
  gerritUrl: computed(() => review.gerritUrl),
  reply: review.reply,
  ask: review.askAgent,
  setDone: review.setDone,
  setGerrit: review.setGerrit,
  onGerrit: computed(() => review.onGerrit),
  blockedChanges,
  blockedFiles,
  movedTo: review.movedTo,
  follow: followThread,
  answering: computed(() => (task.value?.kind === 'answer' ? task.value.id : null)),
});

const comments = computed(() => review.comments());
/// How many comments the change on the screen carries.
const here = computed(() => (changeKey.value ? (countOf.value.get(changeKey.value) ?? 0) : 0));
/// How many threads of reviewers wait in each change.
const gerritCounts = computed(
  () => new Map([...openGerrit.value].map(([key, threads]) => [key, threads.length])),
);
/// The two settings the browser owns rather than the server.
const codeStyle = computed(() => ({
  '--code-size': `${config.value?.diff.fontSize ?? 12}px`,
  '--tab-width': String(config.value?.diff.tabWidth ?? 8),
}));

const change = computed(() => series.value?.changes.find((c) => c.key === changeKey.value) ?? null);

/// A move of the reader, in the browser history.
///
/// The place the reader is going to is written first, so Back answers the
/// moment they click. What the move landed on is written over that entry,
/// because opening a change lands on a file of it, and the reader made one
/// move rather than two.
///
/// Only the newest move writes what it landed on. Picking a file while the
/// change is still loading is two moves that overlap, and the older one
/// must not put its place over the newer one.
let moves = 0;

async function goTo(intent: Place | null, move: Promise<unknown>) {
  const mine = (moves += 1);
  write(intent, 'push');
  await move;

  if (mine === moves) {
    write(place.value, 'replace');
  }
}

function write(at: Place | null, how: 'push' | 'replace') {
  const shown = parse(location.hash);
  if (!at || same(at, shown)) {
    return;
  }

  // The first place of a run takes the address the browser opened, so going
  // back from it leaves the page instead of landing on a bare URL.
  if (how === 'push' && shown !== null) {
    history.pushState(null, '', format(at));
  } else {
    history.replaceState(null, '', format(at));
  }
}

/// The other way round: the browser hands a place back, and the reader is
/// put there. Nothing is written, because that entry is already the one the
/// history is on.
function onPop() {
  const at = parse(location.hash);
  if (at) {
    void review.openPlace(at);
  }
}

function goToChange(key: string) {
  return goTo({ change: key }, review.openChange(key));
}

function goToFile(path: string) {
  // The drawer stood over the diff the reader asked for.
  drawer.value = false;
  const at = place.value;
  return goTo(at && { ...at, file: path }, review.openFile(path));
}

/// A row of the file table opens its diff under it, and closes it when it
/// is the open one, the way a row of Gerrit expands.
async function toggleFile(path: string) {
  if (path !== filePath.value) {
    await goToFile(path);
    // The row comes to the top, so its diff is on the screen under it.
    await nextTick();
    document
      .querySelector('.work .file-row.is-picked')
      ?.scrollIntoView({ block: 'start', behavior: 'smooth' });
    return;
  }
  const at = place.value;
  return goTo(at && { ...at, file: undefined }, Promise.resolve(review.closeFile()));
}

/// Open the page of one file, as the name of a file on Gerrit does.
function goToFilePage(path: string) {
  drawer.value = false;
  const at = place.value;
  return goTo(at && { ...at, file: path, view: 'file' }, review.openFilePage(path));
}

/// Back up from the page of a file to the change page, as `u` does on
/// Gerrit. The file stays open under its row.
async function goUp() {
  const at = place.value;
  fileView.value = false;
  await goTo(at && { ...at, view: undefined }, Promise.resolve());
  await nextTick();
  document.querySelector('.work .file-row.is-picked')?.scrollIntoView({ block: 'start' });
}

function goToVersion(ps: number | undefined, base: string | undefined) {
  const at = place.value;
  return goTo(at && { ...at, ps, base }, review.openPatchSet(ps, base));
}

/// A remark, with the lines it covers. A line of the blame is no remark,
/// and has no id.
type Target = Remark & {
  id?: string;
  anchor?: Pick<Anchor, 'file' | 'side' | 'startLine' | 'endLine'> | null;
};

/// Open the place a remark speaks of: the change, then the file on a
/// version that shows the remark, then the lines it covers.
async function goToComment(key: string, remark: Target) {
  const anchor = remark.anchor;
  // In the Gerrit-like layout a remark opens on the page of its file, as a
  // comment of Gerrit opens its diff page.
  const page = gerritLike.value && Boolean(anchor?.file);
  drawer.value = false;
  const move = review.openRemark(key, remark);
  if (page) {
    fileView.value = true;
  }
  await goTo(
    { change: key, file: anchor?.file || undefined, view: page ? 'file' : undefined },
    move,
  );

  // The lines of another file are not the lines of the remark.
  if (!anchor || !(await move)) {
    return;
  }
  // The diff may stand the remark away from its anchor: a remark of the
  // version on the left stands in the old column, and a remark that moved
  // stands on its new line.
  const placed = remark.id === undefined ? undefined : review.placement(remark.id);
  const side = placed?.side ?? anchor.side;
  const start = placed ? placed.line : anchor.startLine;
  const end = (placed ? placed.endLine : anchor.endLine) ?? start;
  if (start !== null && end !== null) {
    await nextTick();
    await diffView.value?.revealLines(side, start, end);
  }
}

/// Open the change that wrote a line of the blame, on that line. The commit
/// added it, so the line stands on the new side of its diff.
function goToBlame(at: BlameLine) {
  const target = review.blameTarget(at.commit.commit);
  if (target && 'key' in target) {
    const line = { file: at.commit.path, side: 'new' as const, startLine: at.origin };
    void goToComment(target.key, {
      commit: at.commit.commit,
      anchor: { ...line, endLine: at.origin },
    });
  }
}

/// Open a thread on the newest version, from the copy that stands where it
/// was before a migrate.
async function followThread(id: string) {
  const last = patchSets.value[patchSets.value.length - 1]?.number;
  await goToVersion(last, undefined);
  const thread = review.review?.comments.find((c) => c.id === id);
  if (changeKey.value && thread?.anchor) {
    await goToComment(changeKey.value, thread);
  }
}

/// Move to the file before or after the one being read.
function stepFile(by: number) {
  const paths = files.value.filter(readable).map((f) => f.path);
  const at = filePath.value === null ? -1 : paths.indexOf(filePath.value);
  const next = paths[Math.min(Math.max(at + by, 0), paths.length - 1)];
  if (next) {
    void goToFile(next);
  }
}
const stranded = computed(() => review.stranded());
/// What Gerrit already holds for the change being read, and the part of it
/// this version has no line for.
const postedStranded = computed(() => review.postedStranded());
/// The files of the change, so the diff can tell a remark about a file that
/// is still here from one about a file the change no longer touches.
const paths = computed(() => files.value.map((file) => file.path));
const copied = ref(false);
const prefs = ref(false);
const helping = ref(false);
const diffView = ref<InstanceType<typeof DiffView> | null>(null);
/// Whether the left pane is open. The series pane starts open. The file
/// pane of the Gerrit-like layout has one choice per page: the change page
/// lists the files already, so the pane starts closed there and open on the
/// page of a file. A toggle changes the choice of its page only.
type PaneKey = 'qreview.side' | 'qreview.files.change' | 'qreview.files.file';
const paneShown = ref<Record<PaneKey, boolean>>({
  'qreview.side': localStorage.getItem('qreview.side') !== 'hidden',
  'qreview.files.change': localStorage.getItem('qreview.files.change') === 'shown',
  'qreview.files.file': localStorage.getItem('qreview.files.file') !== 'hidden',
});
const paneKey = computed<PaneKey>(() =>
  !gerritLike.value
    ? 'qreview.side'
    : fileView.value
      ? 'qreview.files.file'
      : 'qreview.files.change',
);
const side = computed(() => paneShown.value[paneKey.value]);

/// On a narrow window the series pane is a drawer over the diff. It opens
/// on demand and closes once a file is picked. The choice kept for a wide
/// window does not apply: an open pane there would hide the whole diff.
const narrow = useMedia(NARROW);
const drawer = ref(false);
const showSide = computed(() => (narrow.value ? drawer.value : side.value));
watch(narrow, () => {
  drawer.value = false;
});

/// The buttons of the top bar go into a menu once they no longer fit on
/// its line. The width decides, not a breakpoint: the counts, the state of
/// the agent and the chips of Gerrit change what the bar needs.
const topBar = ref<HTMLElement | null>(null);
const actions = ref<HTMLElement | null>(null);
const compact = ref(false);
const menuOpen = ref(false);
/// How wide the bar was when its buttons stopped fitting. Wider than that,
/// they fit again.
let neededWidth = 0;

function fitBar() {
  const bar = topBar.value;
  const row = actions.value;
  if (!bar || !row) {
    return;
  }
  if (!compact.value) {
    const over = row.scrollWidth - row.clientWidth;
    if (over > 1) {
      neededWidth = bar.clientWidth + over;
      compact.value = true;
    }
  } else if (bar.clientWidth >= neededWidth) {
    compact.value = false;
    menuOpen.value = false;
    // Measure again: a count may have grown while the menu held it.
    void nextTick(fitBar);
  }
}

const barWatch = new ResizeObserver(fitBar);
watch(topBar, (bar, old) => {
  if (old) {
    barWatch.unobserve(old);
  }
  if (bar) {
    barWatch.observe(bar);
  }
});
// A count or a chip that appears changes the width the bar needs.
onUpdated(fitBar);

/// A tap outside the menu closes it, as any menu does.
function closeMenu(event: PointerEvent) {
  const at = event.target as Element | null;
  if (menuOpen.value && !at?.closest('.bar-tools, .menu-toggle')) {
    menuOpen.value = false;
  }
}

/// Two columns of code do not fit a narrow window, so the diff opens
/// unified there, as on Gerrit. The reader can still switch, for this
/// window only: the preference is for the wide one.
const unifiedOnly = useMedia(UNIFIED_ONLY);
const splitHere = ref(false);
const shownSplit = computed(() => (unifiedOnly.value ? splitHere.value : split.value));
function setSplit(value: boolean) {
  if (unifiedOnly.value) {
    splitHere.value = value;
  } else {
    review.setSplit(value);
  }
}

/// What the diff view is given, wherever it stands: under its row, or on
/// the page of its file.
const diffBinds = computed(() => ({
  changeKey: changeKey.value ?? '',
  draftsMoved: draftsMoved.value,
  diff: diff.value!,
  split: shownSplit.value,
  wrap: wrap.value,
  comments: comments.value,
  stranded: stranded.value,
  paths: paths.value,
  currentSha: currentSha.value,
  sets: patchSets.value,
  placement: review.placement,
  posted: review.postedRoots,
  postedPlacement: review.postedPlacement,
  postedStranded: postedStranded.value,
  readOnly: readingOlder.value,
  loadLines: review.loadLines,
  blame: blameLines.value,
  blameBusy: blameBusy.value,
  blameTarget: review.blameTarget,
  loadRendered: review.loadRendered,
  drawnUrl: review.drawnUrl,
}));

const diffOn = {
  'update:split': setSplit,
  'update:blame': () => review.toggleBlame(),
  'open-blame': (at: BlameLine) => goToBlame(at),
  'blame-shown': (commits: string[]) => review.findOnGerrit(commits),
  add: review.addComment,
  edit: (id: string, body: string) => review.editComment(id, { body }),
  remove: review.deleteComment,
};

/// How wide the left pane is: the series in the classic layout, the files
/// in the Gerrit-like one. The browser keeps it, not the configuration
/// file: it belongs to this screen, not to the tool.
const SIDE_MIN = 130;
const sideWidth = ref(Number(localStorage.getItem('qreview.side.width')) || 272);

function widen(by: number) {
  const room = Math.max(SIDE_MIN, window.innerWidth - 320);
  sideWidth.value = Math.min(Math.max(sideWidth.value + by, SIDE_MIN), room);
}

function keepWidth() {
  localStorage.setItem('qreview.side.width', String(Math.round(sideWidth.value)));
}
const pane = ref<InstanceType<typeof SidePane> | null>(null);

/// The tab under the change page, as Gerrit has Files and Comments.
const tab = ref<'files' | 'comments'>('files');

/// The threads of Gerrit on the change being read, every patch set
/// together, as the Comments tab of Gerrit lists them.
const threadsHere = computed(
  () => gerritThreads.value.find((c) => c.key === changeKey.value)?.threads ?? [],
);
/// The remarks of the review on the change being read: the first of each
/// thread.
const remarksHere = computed(
  () =>
    written.value
      .find((c) => c.key === changeKey.value)
      ?.comments.filter((c) => c.parent === null) ?? [],
);
/// What the Comments tab counts, as Gerrit counts its unresolved threads.
const unresolvedHere = computed(
  () =>
    threadsHere.value.filter((t) => t.unresolved).length +
    remarksHere.value.filter((c) => !c.done).length,
);
const fileTable = ref<InstanceType<typeof FileTable> | null>(null);
/// The file pane of the Gerrit-like layout.
const filePane = ref<InstanceType<typeof FilePane> | null>(null);

/// The agent that the server starts, in a pane on the right. The browser
/// keeps whether it shows and how wide it is, as for the series pane.
const hasAgent = computed(() => Boolean(config.value?.agent?.command));
const agentShown = ref(localStorage.getItem('qreview.agent') === 'shown');
const AGENT_MIN = 280;
const agentWidth = ref(Number(localStorage.getItem('qreview.agent.width')) || 560);
const agentPane = ref<InstanceType<typeof AgentPane> | null>(null);
const showAgent = computed(() => hasAgent.value && agentShown.value);

function setAgentShown(shown: boolean) {
  agentShown.value = shown;
  localStorage.setItem('qreview.agent', shown ? 'shown' : 'hidden');
}

/// Show the pane and put the keyboard in the terminal.
function toAgent() {
  setAgentShown(true);
  void nextTick(() => agentPane.value?.focus());
}

/// The bar sits left of the pane: a move to the right narrows it.
function widenAgent(by: number) {
  const room = Math.max(AGENT_MIN, window.innerWidth - 360);
  agentWidth.value = Math.min(Math.max(agentWidth.value - by, AGENT_MIN), room);
}

function keepAgentWidth() {
  localStorage.setItem('qreview.agent.width', String(Math.round(agentWidth.value)));
}

/// The banner of an agent that left: the server started it, so it can
/// start it again. The pane says why, if it fails.
async function startAgentAgain() {
  toAgent();
  await api.agentStart().catch(() => undefined);
}

function toggleSide() {
  if (narrow.value) {
    drawer.value = !drawer.value;
    return;
  }
  const key = paneKey.value;
  paneShown.value[key] = !paneShown.value[key];
  localStorage.setItem(key, paneShown.value[key] ? 'shown' : 'hidden');
}

async function copy(scope: 'change' | 'series') {
  await review.copyExport(scope);
  copied.value = true;
  window.setTimeout(() => {
    copied.value = false;
  }, 2000);
}

/// Move through the review without the mouse.
///
/// j and k walk the files, n and p walk the changes, u swaps the two diff
/// views, [ hides the sidebar, and / jumps to the filter. A key typed into a
/// field is the text of that field and nothing else.
function onKey(event: KeyboardEvent) {
  const target = event.target as HTMLElement | null;
  const typing =
    target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA' || target?.isContentEditable;
  // The one chord outside a box. In a box it saves and asks; here it asks
  // about the thread on the line of the cursor.
  if (!typing && event.ctrlKey && event.shiftKey && event.key === 'Enter') {
    const id = diffView.value?.threadHere();
    if (id) {
      event.preventDefault();
      void review.askAgent(id);
    }
    return;
  }
  if (typing || event.metaKey || event.ctrlKey || event.altKey) {
    return;
  }

  switch (event.key) {
    // The same keys Gerrit uses.
    case 'j':
      diffView.value?.moveLine(1);
      break;
    case 'k':
      diffView.value?.moveLine(-1);
      break;
    case '.':
      diffView.value?.cursorToScreen();
      break;
    case 'n':
      diffView.value?.moveHunk(1);
      break;
    case 'p':
      diffView.value?.moveHunk(-1);
      break;
    case 'N':
      void diffView.value?.moveThread(1);
      break;
    case 'P':
      void diffView.value?.moveThread(-1);
      break;
    case 'X':
      void diffView.value?.toggleContext();
      break;
    case 'e':
      diffView.value?.foldThreads(false);
      break;
    case 'E':
      diffView.value?.foldThreads(true);
      break;
    case ']':
      stepFile(1);
      break;
    case '[':
      stepFile(-1);
      break;
    case 'J':
    case 'K': {
      const keys = series.value?.changes.map((c) => c.key) ?? [];
      const at = changeKey.value === null ? -1 : keys.indexOf(changeKey.value);
      const next = keys[Math.min(Math.max(at + (event.key === 'J' ? 1 : -1), 0), keys.length - 1)];
      if (next) {
        void goToChange(next);
      }
      break;
    }
    case 'c':
      diffView.value?.commentHere();
      break;
    case 'a':
      openFix('change');
      break;
    case 'A':
      openFix('series');
      break;
    case 'v':
      diffView.value?.startRange();
      break;
    case 'u':
      // Up to the change, as on Gerrit. The classic layout folds its pane.
      if (gerritLike.value) {
        if (fileView.value) {
          void goUp();
        }
      } else {
        toggleSide();
      }
      break;
    case 'b':
      review.toggleBlame();
      break;
    case 'm':
      setSplit(!shownSplit.value);
      break;
    case 'r':
      // Gerrit marks a file. qreview marks the change, as its series does.
      if (change.value) {
        void review.markChange(change.value.key, !change.value.reviewed);
      }
      break;
    case ',':
      prefs.value = true;
      break;
    case '?':
      helping.value = true;
      break;
    case 'Escape':
      prefs.value = false;
      helping.value = false;
      menuOpen.value = false;
      drawer.value = false;
      diffView.value?.clearPicked();
      break;
    case '/':
      // The file pane stays on its page; the table needs the change page.
      if (gerritLike.value && showSide.value) {
        void nextTick(() => filePane.value?.focusFilter());
      } else if (gerritLike.value) {
        if (fileView.value) {
          void goUp();
        }
        tab.value = 'files';
        void nextTick(() => fileTable.value?.focusFilter());
      } else {
        if (!showSide.value) {
          toggleSide();
        }
        pane.value?.focusFilter();
      }
      break;
    default:
      return;
  }

  // The key did something, so it must not also be typed. `c` opens a box and
  // puts the keyboard in it, and the letter would land in the box before the
  // reader wrote a word.
  event.preventDefault();
}

/// The reader can follow the system or say outright. `system` leaves the
/// attribute off, so the media query decides. A theme of the user sets the
/// mode of its base, and its colors on top.
watch(() => config.value?.ui, applyTheme, { immediate: true, deep: true });

/// The tab names the tool, then the repository and the change being read.
///
/// The name comes first, so a tab is qreview at a glance among the other
/// tabs of the browser. The rest follows, because a reader opens one window
/// per review and a row of tabs that all say `qreview` says nothing about
/// which is which.
///
/// A thread that waits for the reader puts its count first, so the reader
/// sees it from another window.
watch(
  [
    () => series.value?.repo.name,
    () => change.value?.subject,
    () => blockedThreads.value.length,
    () => turnMark.value,
    () => working.value || asking.value,
    () => stopped.value,
  ],
  ([repo, subject, waiting, turn, busy, over]) => {
    questions.value = waiting;
    const name = ['qreview', repo, subject].filter(Boolean).join(' · ');
    // The tab says whose turn it is, seen from among many: the agent's while
    // it works, the reader's once it is done and until they come back.
    // The hourglass first: a question asked on another thread still runs.
    // A stopped server ends every turn.
    const head = over
      ? '⏹'
      : [busy ? '⏳' : turn, waiting ? `(${waiting})` : ''].filter(Boolean).join(' ');
    document.title = head ? `${head} ${name}` : name;
  },
  { immediate: true },
);

watch(
  () =>
    signalOf({
      stopped: stopped.value,
      left: agentLeft.value,
      working: working.value || task.value !== null,
      agent: agent.value,
    }),
  (signal) => void showSignal(signal),
  { immediate: true },
);

/// What the server waits on now, such as a query to Gerrit: on a slow link,
/// a page that only waits looks broken.
const waiting = ref<Waiting[]>([]);
/// The Trace window: the lines of `--trace`, without a restart.
const tracing = ref(false);
let watchServer: ReturnType<typeof setInterval> | undefined;
async function readActivity() {
  if (document.visibilityState !== 'visible' || stopped.value) {
    return;
  }
  try {
    waiting.value = (await api.activity()).waiting;
  } catch {
    waiting.value = [];
  }
}
/// The call that has waited the longest. A short one would only flicker.
const slowest = computed(() => {
  const first = waiting.value[0];
  return first && first.ms >= 300 ? first : null;
});

onMounted(() => {
  void goTo(null, review.load(parse(location.hash)));
  window.addEventListener('keydown', onKey);
  void review.listen();
  window.addEventListener('popstate', onPop);
  window.addEventListener('pointerdown', closeMenu);
  watchServer = setInterval(() => void readActivity(), 1000);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey);
  window.removeEventListener('popstate', onPop);
  window.removeEventListener('pointerdown', closeMenu);
  barWatch.disconnect();
  clearInterval(watchServer);
});
</script>

<template>
  <div class="shell" :class="{ 'show-ws': config?.diff.showWhitespace ?? true }" :style="codeStyle">
    <header ref="topBar" class="top-bar" :class="{ compact }">
      <button
        type="button"
        class="side-toggle"
        :aria-label="gerritLike ? 'The files' : 'The series'"
        :aria-pressed="showSide"
        :title="gerritLike ? 'Show or hide the files' : 'Show or hide the series ( u )'"
        @click="toggleSide"
      >
        {{ showSide ? '«' : '»' }}
      </button>
      <img class="logo" src="/logo.svg" alt="" width="18" height="18" />
      <h1>qreview</h1>
      <p v-if="series" class="repo">{{ series.repo.remote ?? series.repo.root }}</p>

      <span ref="actions" class="bar-actions">
        <button
          v-if="activity && task?.key"
          type="button"
          class="agent-working"
          role="status"
          :title="activity.title ? `${activity.title}\n\nOpen it` : 'Open it'"
          @click="openTask"
        >
          <span>{{ activity.text }}</span>
        </button>
        <span v-else-if="activity" class="agent-working" role="status"
          ><span>{{ activity.text }}</span></span
        >
        <span v-else-if="working" class="agent-working" role="status"
          ><span>Agent working…</span></span
        >
        <span
          v-else-if="agent"
          class="agent-on"
          role="status"
          title="An agent listens: Ask agent and Fix reach it"
          >Agent connected</span
        >
        <button
          v-if="seriesSend.withAgent.length > 0"
          type="button"
          class="chip chip-gerrit agent-sending"
          :title="
            agent
              ? 'The agent creates these drafts on Gerrit. Open to send them again if it missed them'
              : 'The agent left before it reported these remarks'
          "
          @click="openSend('handed')"
        >
          {{ agent ? 'Agent sending' : 'Held by the agent'
          }}<span class="count"> · {{ seriesSend.withAgent.length }}</span>
        </button>
        <button
          v-if="hereSend.toSend.length > 0"
          type="button"
          class="chip chip-gerrit"
          :title="noSend ?? `Send the remarks for Gerrit of this change, as drafts${sendHow}`"
          @click="openSend('change')"
        >
          Send to Gerrit<span class="count"> · {{ hereSend.toSend.length }}</span>
        </button>
        <button
          v-if="seriesSend.toSend.length > hereSend.toSend.length"
          type="button"
          class="chip chip-gerrit"
          :title="noSend ?? `Send the remarks for Gerrit of every change, as drafts${sendHow}`"
          @click="openSend('series')"
        >
          Send the series<span class="count"> · {{ seriesSend.toSend.length }}</span>
        </button>
        <button
          v-if="compact"
          type="button"
          class="chip menu-toggle"
          aria-label="More actions"
          title="More actions"
          aria-controls="bar-tools"
          :aria-expanded="menuOpen"
          @click="menuOpen = !menuOpen"
        >
          ⋯
        </button>
        <!-- The buttons that go into the menu when the bar is too narrow.
             Send stays out: it is the last step of a review on a phone. -->
        <span
          id="bar-tools"
          class="bar-tools"
          :class="{ 'is-menu': compact, 'is-open': menuOpen }"
          @click="menuOpen = false"
        >
          <button
            type="button"
            class="chip chip-fix"
            :title="noFix ?? 'Ask the agent to fix this change (a)'"
            :disabled="!agent || working || !changeKey"
            @click="openFix('change')"
          >
            Fix this change<span v-if="openHere.length" class="count">
              · {{ openHere.length }}</span
            >
          </button>
          <button
            type="button"
            class="chip chip-fix"
            :title="noFix ?? 'Ask the agent to fix every change of the series (A)'"
            :disabled="!agent || working"
            @click="openFix('series')"
          >
            Fix the series<span v-if="openSeries.length" class="count">
              · {{ openSeries.length }}</span
            >
          </button>
          <button
            type="button"
            class="chip"
            title="Delete the done threads of this change"
            :disabled="doneHere.length === 0 || cleaning !== null"
            @click="confirmingClean = true"
          >
            Clean<span v-if="doneHere.length" class="count"> · {{ doneHere.length }}</span>
          </button>
          <button
            type="button"
            class="chip"
            title="This change, as Markdown"
            :disabled="here === 0"
            @click="copy('change')"
          >
            Copy this change<span v-if="here" class="count"> · {{ here }}</span>
          </button>
          <button
            type="button"
            class="chip"
            title="The whole series"
            :disabled="total === 0"
            @click="copy('series')"
          >
            Copy the series<span v-if="total" class="count"> · {{ total }}</span>
          </button>
          <button
            type="button"
            class="chip"
            aria-label="Read the repository again"
            title="Read the repository again"
            :disabled="busy"
            @click="goTo(null, review.refresh())"
          >
            ⟳<span class="in-menu"> Read again</span>
          </button>
          <button
            type="button"
            class="chip"
            title="Keyboard shortcuts ( ? )"
            @click="helping = true"
          >
            ?<span class="in-menu"> Keyboard shortcuts</span>
          </button>
          <button
            v-if="hasAgent"
            type="button"
            class="chip"
            :aria-pressed="showAgent"
            title="Show or hide the agent"
            @click="showAgent ? setAgentShown(false) : toAgent()"
          >
            Agent
          </button>
          <button type="button" class="chip" title="Preferences ( , )" @click="prefs = true">
            ⚙<span class="in-menu"> Preferences</span>
          </button>
          <button
            type="button"
            class="quiet version"
            :title="`qreview ${build}`"
            aria-label="Open the trace"
            @click="tracing = true"
          >
            {{ version }}
          </button>
        </span>
        <span v-if="copied" role="status" class="copied">copied</span>
        <button
          v-if="slowest"
          type="button"
          class="server-waits"
          role="status"
          :title="`${waiting.map((call) => call.what).join('\n')}\n\nOpen the trace`"
          @click="tracing = true"
        >
          <span class="server-waits-what">{{ slowest.what }}</span>
          · {{ (slowest.ms / 1000).toFixed(0) }}s<span v-if="waiting.length > 1">
            +{{ waiting.length - 1 }}</span
          >
        </button>
        <a
          v-if="release?.newer"
          class="newer"
          :href="release.url ?? undefined"
          :target="release.url ? '_blank' : undefined"
          rel="noreferrer"
          :title="`You are running ${version}`"
          >{{ release.latest }} available</a
        >
      </span>
    </header>

    <p v-if="stopped" role="alert" class="stopped">
      The qreview server stopped. Close this tab. To review again, run <code>qreview</code> in the
      terminal.
      <template v-if="unsaved">
        Copy your unsaved remarks first: a new server may not see them.
      </template>
    </p>
    <p v-else-if="agentLeft && hasAgent && process !== 'running'" role="status" class="agent-left">
      The agent stopped.
      <button type="button" class="action" @click="startAgentAgain">Start it again</button>
    </p>
    <p v-else-if="agentLeft" role="status" class="agent-left">
      The agent stopped listening. To reattach it, ask it to run <code>qreview wait</code> again.
    </p>
    <!-- Once the server is gone, each request fails for that one reason,
       and the banner above already gives it. -->
    <p v-if="error && !stopped" role="alert" class="error">{{ error }}</p>

    <div class="stage">
      <!-- The Gerrit-like layout: the file pane on the left, as the series
         pane of the classic layout, and the two pages of Gerrit beside it. -->
      <main
        v-if="series && gerritLike"
        class="body"
        :class="{ 'no-side': !showSide || narrow, drawer: narrow && showSide }"
        :style="
          showSide && !narrow
            ? { gridTemplateColumns: `${sideWidth}px 6px minmax(0, 1fr)` }
            : undefined
        "
      >
        <div v-if="narrow && showSide" class="scrim" aria-hidden="true" @click="drawer = false" />
        <FilePane
          v-if="showSide"
          ref="filePane"
          :files="files"
          :file-path="filePath"
          :selected="changeKey"
          :loading-files="loadingFiles"
          :in-file="inFile"
          :posted-in-file="postedInFile"
          :written="written"
          :gerrit-waiting="gerritWaiting"
          :gerrit-reading="gerritReading"
          @open-file="goToFilePage"
          @go="goToComment"
        />
        <PaneSplit
          v-if="showSide && !narrow"
          direction="vertical"
          label="Make the file pane wider or narrower"
          @move="widen"
          @done="keepWidth"
        />
        <section class="work gerrit-like">
          <!-- The page of one file, as the diff page of Gerrit: the change and
             the file on top, the versions under them, then the diff. -->
          <template v-if="fileView">
            <FileHeader
              :change="change"
              :gerrit="gerrit"
              :files="files"
              :file-path="filePath"
              @open="goToFilePage"
              @step="stepFile"
              @up="goUp"
            />
            <PatchSetBar
              :sets="patchSets"
              :current="patchSet"
              :against="against"
              :gerrit="gerrit"
              :parents="change?.parents ?? []"
              @open="goToVersion"
              @fetch="review.fetchPatchSet"
            />
            <MergeBar
              v-if="onMerge"
              :base="against"
              :list="mergeList"
              @show-list="review.loadMergeList()"
            />
            <div class="diff-slot">
              <DiffView v-if="diff" ref="diffView" class="grow" v-bind="diffBinds" v-on="diffOn" />
              <LoadingVeil :when="loadingDiff || loadingFiles" label="Reading the file" />
            </div>
          </template>
          <!-- The change page of Gerrit: what the server knows, the message
             and the relation chain on top, then the versions and the files.
             The page scrolls as one, and a diff opens under its row. -->
          <template v-else>
            <ChangeBar
              :change="change"
              :files="files"
              :file-path="filePath"
              :gerrit="gerrit"
              @step="stepFile"
            />
            <div class="change-page">
              <div class="change-head">
                <ChangeInfo boxed :gerrit="gerrit" :sets="patchSets" :change="change" />
                <CommitMessage :change-key="changeKey" :patch-set="patchSet" :change="change" />
                <RelationChain
                  :series="series"
                  :selected="changeKey"
                  :busy="busy"
                  :batch="batchSize"
                  :counts="listedCount"
                  :gerrit-counts="gerritCounts"
                  @open-change="goToChange"
                  @mark="review.markChange"
                  @more="(count?: number) => review.loadMore(count)"
                />
              </div>
              <PatchSetBar
                :sets="patchSets"
                :current="patchSet"
                :against="against"
                :gerrit="gerrit"
                :parents="change?.parents ?? []"
                @open="goToVersion"
                @fetch="review.fetchPatchSet"
              />
              <MergeBar
                v-if="onMerge"
                :base="against"
                :list="mergeList"
                @show-list="review.loadMergeList()"
              />
              <div class="tabs" role="tablist">
                <button
                  type="button"
                  role="tab"
                  class="tab"
                  :aria-selected="tab === 'files'"
                  @click="tab = 'files'"
                >
                  Files
                </button>
                <button
                  type="button"
                  role="tab"
                  class="tab"
                  :aria-selected="tab === 'comments'"
                  @click="tab = 'comments'"
                >
                  Comments
                  <span v-if="unresolvedHere > 0" class="tab-count">{{ unresolvedHere }}</span>
                </button>
              </div>
              <FileTable
                v-if="tab === 'files'"
                ref="fileTable"
                :files="files"
                :file-path="filePath"
                :loading="loadingFiles"
                :in-file="inFile"
                :posted-in-file="postedInFile"
                :open-ready="diff !== null && diff.path === filePath"
                @toggle="toggleFile"
                @open="goToFilePage"
              >
                <template #open>
                  <div class="inline-diff">
                    <DiffView
                      v-if="diff"
                      ref="diffView"
                      class="grow"
                      v-bind="diffBinds"
                      v-on="diffOn"
                    />
                    <LoadingVeil :when="loadingDiff" label="Reading the file" />
                  </div>
                </template>
              </FileTable>
              <CommentsTab
                v-else
                :threads="threadsHere"
                :remarks="remarksHere"
                :rest="gerritThreads.length > 0"
                :gerrit="gerrit !== null"
                @go="(remark) => changeKey && goToComment(changeKey, remark)"
              />
              <p v-if="files.length === 0 && !loadingFiles" class="note">
                This change touches no file.
              </p>
            </div>
          </template>
        </section>
      </main>
      <!-- The classic layout: the series pane on the left, one diff on the
         right. -->
      <main
        v-else-if="series"
        class="body"
        :class="{ 'no-side': !showSide || narrow, drawer: narrow && showSide }"
        :style="
          showSide && !narrow
            ? { gridTemplateColumns: `${sideWidth}px 6px minmax(0, 1fr)` }
            : undefined
        "
      >
        <!-- On a narrow window the pane is a drawer, and a tap beside it
           closes it. -->
        <div v-if="narrow && showSide" class="scrim" aria-hidden="true" @click="drawer = false" />
        <SidePane
          v-if="showSide"
          ref="pane"
          :series="series"
          :selected="changeKey"
          :files="files"
          :file-path="filePath"
          :busy="busy"
          :batch="batchSize"
          :loading-files="loadingFiles"
          :counts="listedCount"
          :gerrit-counts="gerritCounts"
          :gerrit-waiting="gerritWaiting"
          :gerrit-reading="gerritReading"
          :written="written"
          :in-file="inFile"
          :posted-in-file="postedInFile"
          @open-change="goToChange"
          @open-file="goToFile"
          @go="goToComment"
          @mark="review.markChange"
          @more="(count?: number) => review.loadMore(count)"
        />

        <PaneSplit
          v-if="showSide && !narrow"
          direction="vertical"
          label="Make the series pane wider or narrower"
          @move="widen"
          @done="keepWidth"
        />

        <section class="work">
          <ChangeBar
            :change="change"
            :files="files"
            :file-path="filePath"
            :gerrit="gerrit"
            @step="stepFile"
          />
          <ChangeInfo :gerrit="gerrit" :sets="patchSets" />
          <PatchSetBar
            :sets="patchSets"
            :current="patchSet"
            :against="against"
            :gerrit="gerrit"
            :parents="change?.parents ?? []"
            @open="goToVersion"
            @fetch="review.fetchPatchSet"
          />
          <MergeBar
            v-if="onMerge"
            :base="against"
            :list="mergeList"
            @show-list="review.loadMergeList()"
          />
          <div class="diff-slot">
            <DiffView v-if="diff" ref="diffView" class="grow" v-bind="diffBinds" v-on="diffOn" />
            <p v-else class="note">
              {{
                files.length === 0
                  ? 'This change touches no file.'
                  : 'Pick a file to read its diff.'
              }}
            </p>
            <!-- The file list is read first, and the diff on the screen is
               the one from before until the new one lands. -->
            <LoadingVeil :when="loadingDiff || loadingFiles" label="Reading the file" />
          </div>
        </section>
      </main>

      <p v-else class="note">Reading the repository…</p>

      <!-- On a narrow window the pane covers the review, as the series
           drawer does. -->
      <template v-if="showAgent">
        <PaneSplit
          v-if="!narrow"
          direction="vertical"
          label="Make the agent pane wider or narrower"
          @move="widenAgent"
          @done="keepAgentWidth"
        />
        <AgentPane
          ref="agentPane"
          :class="{ 'is-full': narrow }"
          :style="narrow ? undefined : { width: `${agentWidth}px` }"
          :process="process"
          :stopped="stopped"
          :theme-key="config?.ui.theme ?? ''"
          @close="setAgentShown(false)"
        />
      </template>
    </div>

    <PreferencesDialog
      v-if="prefs && config"
      :config="config"
      @save="
        (patch) => {
          review.savePrefs(patch);
          prefs = false;
        }
      "
      @close="prefs = false"
    />

    <ShortcutHelp v-if="helping" @close="helping = false" />

    <FixDialog
      v-if="fixing"
      :series="fixing === 'series'"
      :open="fixing === 'series' ? openSeries : openHere"
      :waiting="fixing === 'series' ? blockedThreads : waitingHere"
      :subject-of="subjectOf"
      @send="sendFix"
      @jump="jumpTo"
      @close="fixing = null"
    />

    <SendDialog
      v-if="sending"
      :series="sending !== 'change'"
      :again="sending === 'handed'"
      :held="sending === 'change' ? hereSend.withAgent.length : seriesSend.withAgent.length"
      :staged="sendList"
      :status="gerritStatus"
      :failed="sendErrors"
      :agent="agent"
      :handed="handedPending"
      :sending="sendBusy"
      :subject-of="subjectOf"
      :unpushed="review.unpushed([...new Set(sendList.map((t) => t.key))])"
      @send="sendToGerrit"
      @close="sending = null"
    />

    <TraceDialog v-if="tracing" @close="tracing = false" />
    <CleanDialog
      v-if="confirmingClean"
      :done="doneHere"
      @clean="startClean"
      @close="confirmingClean = false"
    />

    <p v-if="cleaning" class="undo-note" role="status">
      Deleting {{ cleaning.count }} done {{ cleaning.count === 1 ? 'thread' : 'threads' }}…
      <button type="button" class="action" @click="undoClean">Undo</button>
    </p>
  </div>
</template>
