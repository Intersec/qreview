<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, watch } from 'vue';
import BlameCell from './BlameCell.vue';
import BlameTip from './BlameTip.vue';
import CommentBox from './CommentBox.vue';
import CommentCard from './CommentCard.vue';
import ContextBar from './ContextBar.vue';
import CommentCell from './CommentCell.vue';
import DiffRow from './DiffRow.vue';
import ImageView from './ImageView.vue';
import PaneSplit from './PaneSplit.vue';
import PostedCard from './PostedCard.vue';
import RenderedView from './RenderedView.vue';
import { commitsOn, type BlameLine, type BlameTarget } from '@/diff/blame';
import { gaps, type Gap } from '@/diff/gaps';
import { HOVERED, wordAt } from '@/diff/hover';
import { FOLD_DONE, type FoldDone } from '@/diff/threads';
import { COMMIT_MSG, label } from '@/diff/paths';
import { pairs } from '@/diff/pairs';
import { places, slot } from '@/diff/drafts';
import { PLAIN, type Mark } from '@/diff/segments';
import { modeChange } from '@/modes';
import type {
  Comment,
  FileDiff,
  Hunk,
  NewComment,
  PatchSet,
  Placed,
  PostedComment,
  Row,
  Side,
} from '@/api/types';

const props = defineProps<{
  /// The change being read. An unfinished remark is kept under it.
  changeKey: string;
  /// Goes up when a new version moved the unfinished remarks.
  draftsMoved?: number;
  diff: FileDiff;
  split: boolean;
  comments: Comment[];
  /// Where a comment lands in the patch set being read.
  placement: (id: string) => Placed | undefined;
  /// Read a run of lines the diff does not carry.
  loadLines: (from: number, to: number) => Promise<Row[]>;
  /// Read the file rendered, when it is Markdown or AsciiDoc.
  loadRendered: () => Promise<string>;
  /// Where a file that the browser draws is fetched, on either side of the
  /// diff. The new side is the version read.
  drawnUrl: (path: string, side?: Side) => string;
  /// The comments whose line this version does not have any more.
  stranded: Comment[];
  /// The files of the change, so a remark about one it no longer touches
  /// can be told from one about a file that is still here.
  paths: string[];
  /// The sha the change carries now. A remark written on any other one is a
  /// previous remark: it says so, and it is counted nowhere.
  currentSha: string;
  /// The versions of the change, so a previous remark names its patch set.
  sets: PatchSet[];
  /// True while the reader is on a version that is not the newest. An older
  /// version is history: it is read, never written on.
  readOnly: boolean;
  /// What Gerrit already holds for this change. Read only.
  posted: PostedComment[];
  /// Where a Gerrit remark lands in the patch set being read.
  postedPlacement: (id: string) => Placed | undefined;
  /// The Gerrit remarks whose line this version does not have any more.
  postedStranded: PostedComment[];
  /// True when the diff leaves out what differs only by whitespace.
  /// True when a long line is folded rather than scrolled to.
  wrap: boolean;
  /// Who wrote each line of the left side. Null while the blame is off, and
  /// empty while it loads, so the table keeps its shape.
  blame: Map<number, BlameLine> | null;
  /// The whole blame is still on its way, and has been for a while. The
  /// lines of the series may already be in `blame`.
  blameBusy?: boolean;
  /// Where a click on a line of the blame goes, or null when nowhere.
  blameTarget: (commit: string) => BlameTarget | null;
}>();
const emit = defineEmits<{
  'update:split': [value: boolean];
  'update:blame': [];
  'open-blame': [at: BlameLine];
  /// The commits of the blame on the lines on the screen.
  'blame-shown': [commits: string[]];
  add: [comment: NewComment];
  edit: [id: string, body: string];
  remove: [id: string];
}>();

/// The blame column, counted by the rows that span the whole table.
const extra = computed(() => (props.blame ? 1 : 0));

/// The line of the blame under the pointer, and where its cell stands.
const peeking = ref<{ at: BlameLine; cell: DOMRect } | null>(null);

function peek(at: BlameLine, cell: HTMLElement) {
  peeking.value = { at, cell: cell.getBoundingClientRect() };
}

const peekAction = computed(() => {
  const goes = peeking.value && props.blameTarget(peeking.value.at.commit.commit);
  if (!goes) {
    return null;
  }
  return 'url' in goes ? 'Click to open it on Gerrit' : 'Click to open this change';
});

/// The tooltip stands where the cell was. A scroll moves the cell and not
/// the pointer, so the tooltip would point at another line.
function unpeek() {
  peeking.value = null;
}
// A cell that goes away under the pointer never hears it leave.
watch([() => props.blame === null, () => props.diff], unpeek);
onMounted(() => window.addEventListener('scroll', unpeek, true));
onBeforeUnmount(() => window.removeEventListener('scroll', unpeek, true));

/// Above this, the browser spends more time building the DOM than the reader
/// spends reading. The rest is one command away in the terminal.
const MAX_ROWS = 2000;

/// The lines a comment box is open on, as `side:line`.
///
/// More than one, because a box that holds an unfinished remark opens again
/// when the reader comes back to the file.
const writing = ref(new Set<string>());

function opening(row: Row | null, column: Side): boolean {
  return row !== null && writing.value.has(keyIn(row, column));
}

/// What an open box covers, when it was opened on a range.
///
/// The box keeps its own copy. What the reader picks after that belongs to
/// the next comment, and clicking another line must not turn this one into
/// a comment on a single line.
const covered = reactive(new Map<string, Picked>());

function openBox(at: string, range?: Picked) {
  writing.value = new Set(writing.value).add(at);
  if (range) {
    covered.set(at, { ...range });
  }
}

function closeBox(at: string) {
  const rest = new Set(writing.value);
  rest.delete(at);
  writing.value = rest;
  covered.delete(at);
}

/// What a comment would cover: one line, several, or a part of a line.
///
/// A reader picks it with the mouse, by selecting the text, or with the
/// keyboard, by holding shift. It is drawn until the comment is written or
/// the reader picks something else.
interface Picked {
  side: Side;
  start: number;
  end: number;
  /// Where the range opens on `start` and closes on `end`, in UTF-16 units.
  /// Absent when it covers whole lines.
  startChar?: number;
  endChar?: number;
}
const picked = ref<Picked | null>(null);
/// Where the floating button sits, in the coordinates of the window.
const offer = ref<{ x: number; y: number } | null>(null);

/// Which column the reader started a selection in.
///
/// A row of the side by side view is one row of a table, so a selection in
/// one column takes the other one with it, and the clipboard holds every
/// line twice. The other column is made unselectable while the drag lasts.
const selecting = ref<Side | null>(null);

/// The class that leaves one column of the table selectable.
const only = computed(() => (selecting.value ? `only-${selecting.value}` : ''));

function onDown(event: MouseEvent) {
  const from = event.target as HTMLElement | null;
  const cell = from?.closest<HTMLElement>('td.code-cell[data-column]');
  const column = cell?.dataset.column;

  selecting.value = column === 'old' || column === 'new' ? column : null;
  // The word marks split a line into spans, and the selection hangs from
  // those spans. Put the line back together before the drag starts, so the
  // pieces under the selection stay the same until the reader drops it.
  hover(null);
  hovered.value = null;
}

/// The word the pointer was last on. Every row of the file lights it
/// wherever it stands, so a reader follows a name without a click and
/// without a search. It stays lit when the pointer leaves, so the reader can
/// scroll to the other places, the way Gerrit does. A click puts it out.
const hovered = ref<string | null>(null);
provide(HOVERED, hovered);

/// How long the pointer rests on a word before it lights. A pointer that
/// only crosses words on its way must not move the light, as in Gerrit.
const HOVER_DELAY_MS = 200;

/// The word that lights once the pointer has rested on it long enough.
let pending: { word: string; timer: ReturnType<typeof setTimeout> } | null = null;

/// Ask for a word to light after the delay, or, with null, drop the request.
function hover(word: string | null) {
  if (pending?.word === word) {
    return;
  }
  if (pending) {
    clearTimeout(pending.timer);
    pending = null;
  }
  if (word === null || word === hovered.value) {
    return;
  }
  const timer = setTimeout(() => {
    pending = null;
    hovered.value = word;
  }, HOVER_DELAY_MS);
  pending = { word, timer };
}
onBeforeUnmount(() => hover(null));

/// What `e` and `E` asked of the done threads of this file.
const foldDone = ref<FoldDone | null>(null);
provide(FOLD_DONE, foldDone);

function foldThreads(folded: boolean) {
  foldDone.value = { folded };
}

/// True while a remark about the file as a whole is being written.
const aboutFile = ref(false);

/// True while the reader wants a file rendered beside its diff. Nothing
/// renders before they ask, and the pane stays open from one rendered file
/// to the next until they hide it.
const rendered = ref(false);
/// An image that git reads as text, an SVG, is drawn beside its diff. A
/// binary image is drawn in the place of the diff it does not have.
const drawable = computed(() => props.diff.preview === 'image' && !props.diff.binary);
/// An HTML page is drawn beside its diff too. A deleted page has no new
/// side to draw.
const page = computed(() => props.diff.preview === 'page' && props.diff.status !== 'deleted');
const beside = computed(
  () => rendered.value && (props.diff.rendered === true || drawable.value || page.value),
);
/// Beside the pane, the diff has half the width. A table as wide as its
/// longest line would push the bar of a gap under the pane.
const wraps = computed(() => props.wrap || beside.value);

/// The share of the width the rendered pane takes. The browser keeps it, as
/// it keeps the width of the series pane. A share, not pixels, so it holds
/// when the window or the series pane changes width.
const RENDERED_MIN = 240;
const DIFF_MIN = 120;
const RENDERED_SPLIT = 6;
const renderedShare = ref(Number(localStorage.getItem('qreview.rendered.share')) || 0.44);
const body = ref<HTMLElement | null>(null);

/// The bar moves right, so the pane loses what it moved. The diff keeps a
/// floor, so a pane pushed to the left edge still has a diff to follow.
function widenRendered(by: number) {
  const width = body.value?.clientWidth ?? 0;
  if (width === 0) {
    return;
  }
  const room = Math.max(RENDERED_MIN, width - DIFF_MIN - RENDERED_SPLIT);
  const now = Math.min(Math.max(renderedShare.value * width - by, RENDERED_MIN), room);
  renderedShare.value = now / width;
}

function keepRenderedShare() {
  localStorage.setItem('qreview.rendered.share', renderedShare.value.toFixed(4));
}

const pane = ref<HTMLElement | null>(null);
const bar = ref<HTMLElement | null>(null);
const renderedView = ref<InstanceType<typeof RenderedView> | null>(null);
/// The pane sits under the file bar and fills the rest of the height, so it
/// scrolls on its own while the diff scrolls past it.
const paneTop = ref(0);
const paneHeight = ref(0);
let sizes: ResizeObserver | null = null;

onMounted(() => {
  sizes = new ResizeObserver(() => {
    paneTop.value = bar.value?.offsetHeight ?? 0;
    paneHeight.value = (pane.value?.clientHeight ?? 0) - paneTop.value;
  });
  for (const el of [pane.value, bar.value]) {
    if (el) {
      sizes.observe(el);
    }
  }
});
onBeforeUnmount(() => sizes?.disconnect());

/// The first line of the new side that the diff shows under the file bar.
function topLine(): number | null {
  const cells = pane.value?.querySelectorAll<HTMLElement>('td.code-cell[data-side="new"]');
  const under = bar.value?.getBoundingClientRect().bottom;
  if (!cells || cells.length === 0 || under === undefined) {
    return null;
  }
  // The cells stand in the order of the page, so the first one below the
  // bar is found by halves: a large diff has thousands.
  let low = 0;
  let high = cells.length - 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (cells[middle].getBoundingClientRect().bottom > under) {
      high = middle;
    } else {
      low = middle + 1;
    }
  }
  return Number(cells[low].dataset.line);
}

let following = false;

/// Bring the rendered pane to the part of the file the diff shows.
///
/// On a scroll, and when a page arrives: a diff that fits on the screen
/// never scrolls, and the pane must still open on its hunk.
function follow() {
  const line = topLine();
  if (line !== null) {
    renderedView.value?.follow(line);
  }
}

/// Where the diff scrolled to follow the pane. That scroll is not the
/// reader's, and the pane must not follow it back.
let led: number | null = null;

/// Bring a line of the new side under the file bar: the reader scrolled the
/// rendered pane.
function lead(line: number) {
  const scroller = pane.value;
  const cells = scroller?.querySelectorAll<HTMLElement>('td.code-cell[data-side="new"]');
  const under = bar.value?.getBoundingClientRect().bottom;
  if (!scroller || !cells || cells.length === 0 || under === undefined) {
    return;
  }
  // The lines of the new side grow down the page. A line in a folded gap
  // has no cell, and the first line below it stands in.
  let low = 0;
  let high = cells.length - 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (Number(cells[middle].dataset.line) >= line) {
      high = middle;
    } else {
      low = middle + 1;
    }
  }
  scroller.scrollTop += cells[low].getBoundingClientRect().top - under;
  led = scroller.scrollTop;
}

function onScroll() {
  if (!beside.value) {
    return;
  }
  if (led !== null && Math.abs((pane.value?.scrollTop ?? 0) - led) < 1) {
    led = null;
    return;
  }
  if (following) {
    return;
  }
  following = true;
  requestAnimationFrame(() => {
    following = false;
    follow();
  });
}

/// The file that carries what belongs to no file of the change.
///
/// The convention is to write a remark about the whole change on the commit
/// message, which is a file like any other. A change with no message to review
/// falls back to its first file.
const homeFile = computed(() =>
  props.paths.includes(COMMIT_MSG) ? COMMIT_MSG : (props.paths[0] ?? ''),
);
const isHome = computed(() => props.diff.path === homeFile.value);
const isMessage = computed(() => props.diff.path === COMMIT_MSG);

/// What stands before the first line of the file, the way Gerrit puts a
/// remark about a file above line 1 rather than in a band of its own.
///
/// A remark about this file, one this version has no line for, and, on the
/// file that stands for the change, everything that belongs to no file at
/// all.
const beforeFirstLine = computed<Comment[]>(() => {
  const mine = props.comments.filter(
    (comment) => comment.scope === 'file' && comment.anchor?.file === props.diff.path,
  );
  const home = isHome.value
    ? [...props.comments.filter((comment) => comment.scope === 'change'), ...strandedOnChange.value]
    : [];

  return [...home, ...mine, ...strandedHere.value];
});

const postedBeforeFirstLine = computed<PostedComment[]>(() => [
  ...(isHome.value ? postedOnChange.value : []),
  ...loosePosted.value,
  ...postedHere.value,
]);

/// True when anything at all stands above the code.
const opensWithRemarks = computed(
  () =>
    aboutFile.value || beforeFirstLine.value.length > 0 || postedBeforeFirstLine.value.length > 0,
);

/// The context a reader opened, and what is left to open, per gap.
const opened = reactive(new Map<string, Row[]>());
const left = reactive(new Map<string, { from: number; to: number }>());
const loading = ref(false);

/// The moves of the drafts this file has followed. A new version that moved
/// them reopens their boxes where they landed, not where they were.
let seenMoves = props.draftsMoved;
let seenKey = props.changeKey;

/// A new file starts with nothing opened.
watch(
  () => props.diff,
  (fresh, before) => {
    // The context a reader opened belongs to the rows that were there.
    opened.clear();
    left.clear();
    // The rows under the pointer are not the ones it was read from.
    hover(null);
    hovered.value = null;

    const moved = props.draftsMoved !== seenMoves || props.changeKey !== seenKey;
    seenMoves = props.draftsMoved;
    seenKey = props.changeKey;
    if (fresh.path !== before?.path || moved) {
      // A box left open would come back on whatever line of the new file
      // happens to carry the same number. What the reader typed and did not
      // save comes back instead, on the lines it was typed on.
      aboutFile.value = false;
      cursor.value = null;
      // Another file starts with its done threads folded.
      foldDone.value = null;
      writing.value = new Set(places(props.changeKey, fresh.path));

      return;
    }

    // The same file, read again. A box stays open while the line it sits on
    // is still there, so a setting the reader changes does not take it away.
    const here = new Set(
      walkable.value.flatMap((row) => columnsOf(row).map((column) => keyIn(row, column))),
    );
    writing.value = new Set([...writing.value].filter((at) => here.has(at)));
    if (cursor.value !== null && !walkable.value.some((row) => key(row) === cursor.value)) {
      cursor.value = null;
    }
  },
);

type Block = { kind: 'gap'; gap: Gap } | { kind: 'hunk'; hunk: Hunk };

/// The gaps and the hunks, in the order they are read.
const blocks = computed<Block[]>(() => {
  const found = gaps(shown.value, props.diff.lineCount ?? null);
  const out: Block[] = [];

  shown.value.forEach((hunk, index) => {
    const before = found.find((gap) => gap.key === `before-${index}`);
    if (before) {
      out.push({ kind: 'gap', gap: before });
    }
    out.push({ kind: 'hunk', hunk });
  });

  const after = found.find((gap) => gap.key === 'after');
  if (after) {
    out.push({ kind: 'gap', gap: after });
  }
  return out;
});

function rest(gap: Gap): { from: number; to: number } {
  return left.get(gap.key) ?? { from: gap.from, to: gap.to };
}

function isOpen(gap: Gap): boolean {
  const range = rest(gap);
  return range.to < range.from;
}

function rowsOf(gap: Gap): Row[] {
  return opened.get(gap.key) ?? [];
}

/// The lines opened above what is still closed, and the ones below.
///
/// A short step at the top of a gap opens the lines under the code above, so
/// they belong before the bar. A step at the bottom opens the lines over the
/// code below, and they belong after it.
function rowsBefore(gap: Gap): Row[] {
  if (isOpen(gap)) {
    return rowsOf(gap);
  }
  const still = rest(gap);
  return rowsOf(gap).filter((row) => (row.newLine ?? 0) < still.from);
}

function rowsAfter(gap: Gap): Row[] {
  if (isOpen(gap)) {
    return [];
  }
  const still = rest(gap);
  return rowsOf(gap).filter((row) => (row.newLine ?? 0) > still.to);
}

/// Put the lines of a run into the gap, and keep what is still closed.
function fill(gap: Gap, from: number, to: number, fetched: Row[]) {
  for (const row of fetched) {
    row.oldLine = row.newLine === null ? null : row.newLine + gap.offset;
  }

  const before = rowsOf(gap);
  const all = [...before, ...fetched].sort((a, b) => (a.newLine ?? 0) - (b.newLine ?? 0));
  opened.set(gap.key, all);

  const range = rest(gap);
  left.set(gap.key, {
    from: from <= range.from ? to + 1 : range.from,
    to: to >= range.to ? from - 1 : range.to,
  });
}

/// Open a run of the gap.
async function open(gap: Gap, from: number, to: number) {
  if (loading.value) {
    return;
  }
  loading.value = true;
  try {
    fill(gap, from, to, await props.loadLines(from, to));
  } finally {
    loading.value = false;
  }
}

/// Open every line that the gaps still hide. If none is left, fold every
/// gap back. This is `X` in Gerrit.
async function toggleContext() {
  if (loading.value) {
    return;
  }
  const closed = blocks.value.flatMap((block) =>
    block.kind === 'gap' && !isOpen(block.gap) ? [block.gap] : [],
  );
  if (closed.length === 0) {
    foldAll();
    return;
  }

  // One request for all the gaps. The lines of the hunks between them come
  // too, and are dropped. The server leaves the colors out of a run longer
  // than its PLAIN_RUN. Such a run fills the table past MAX_ROWS, the same
  // number, and the table is plain anyway.
  const runs = closed.map(rest);
  const diff = props.diff;
  loading.value = true;
  try {
    const fetched = await props.loadLines(runs[0].from, runs[runs.length - 1].to);
    // If the reader went to another file, these lines are not its lines. If
    // the request failed, the gaps stay closed rather than open on nothing.
    if (props.diff !== diff || fetched.length === 0) {
      return;
    }
    closed.forEach((gap, index) => {
      const { from, to } = runs[index];
      const inside = fetched.filter(
        (row) => row.newLine !== null && row.newLine >= from && row.newLine <= to,
      );
      fill(gap, from, to, inside);
    });
  } finally {
    loading.value = false;
  }
}

/// Fold every gap back to what the diff carries.
///
/// If the keyboard was on a folded line, it goes to the next line that is
/// still shown, so `j` and `k` go on from where the reader was.
function foldAll() {
  const was = walkable.value;
  const at = was.findIndex((row) => key(row) === cursor.value);
  opened.clear();
  left.clear();
  // The rows move, so the button of a selection would float over another
  // line, and a range could end on a line that is not shown.
  clearPicked();

  const kept = new Set(walkable.value);
  if (at === -1 || kept.has(was[at])) {
    return;
  }
  const next =
    was.slice(at).find((row) => kept.has(row)) ??
    [...was.slice(0, at)].reverse().find((row) => kept.has(row));
  cursor.value = null;
  place(next);
}

const total = computed(() => props.diff.hunks.reduce((n, h) => n + h.rows.length, 0));
const capped = computed(() => total.value > MAX_ROWS);

/// The rows on screen: what the diff carries, plus what the reader opened.
const onScreen = computed(
  () =>
    shown.value.reduce((n, h) => n + h.rows.length, 0) +
    [...opened.values()].reduce((n, rows) => n + rows.length, 0),
);

/// True once the table holds more rows than `MAX_ROWS`.
///
/// Every syntax span is a DOM node, and a reader who opened a whole file is
/// looking for a line in it rather than reading it. The colors go for the
/// file as a whole, hunks included: a table colored in patches reads as a
/// bug, not as a rule. Folding the gap back brings them straight back,
/// because the spans never left the browser.
const plain = computed(() => onScreen.value > MAX_ROWS);
provide(PLAIN, plain);

const shown = computed(() => {
  if (!capped.value) {
    return props.diff.hunks;
  }
  const out = [];
  let left = MAX_ROWS;
  for (const hunk of props.diff.hunks) {
    if (left <= 0) {
      break;
    }
    out.push({ ...hunk, rows: hunk.rows.slice(0, left) });
    left -= hunk.rows.length;
  }
  return out;
});

/// The commits of the blame on the lines on the screen, folded lines left
/// out. Only these are worth a question to Gerrit. A string, so that the
/// watch fires when the set changes and not on each new array.
const blameOnScreen = computed(() =>
  props.blame
    ? commitsOn(props.blame, [
        ...shown.value.flatMap((h) => h.rows),
        ...[...opened.values()].flat(),
      ]).join(' ')
    : '',
);
watch(
  blameOnScreen,
  (commits) => {
    if (commits) {
      emit('blame-shown', commits.split(' '));
    }
  },
  { immediate: true },
);

function sideOf(row: Row): Side {
  return row.kind === 'remove' ? 'old' : 'new';
}

function lineOf(row: Row): number | null {
  return row.kind === 'remove' ? row.oldLine : row.newLine;
}

/// The line a column holds on a row, and nothing else.
///
/// A column speaks for one version of the file, so it is the side. A context
/// line stands in both, which is what lets a reader write about the left one.
function lineIn(row: Row | null, column: Side): number | null {
  if (!row) {
    return null;
  }
  return column === 'old' ? row.oldLine : row.newLine;
}

/// The columns a row stands in, left to right.
function columnsOf(row: Row): Side[] {
  const out: Side[] = [];
  if (row.oldLine !== null) {
    out.push('old');
  }
  if (row.newLine !== null) {
    out.push('new');
  }
  return out;
}

/// Where a box or a card sits, as `side:line`. An empty cell holds no place.
function keyIn(row: Row | null, column: Side): string {
  return row ? `${column}:${lineIn(row, column)}` : '';
}

/// The place the keyboard lands on: the side the row itself belongs to.
function key(row: Row): string {
  return keyIn(row, sideOf(row));
}

function at(row: Row | null, column: Side) {
  const line = lineIn(row, column);
  if (!row || line === null) {
    return [];
  }
  return props.comments.filter((comment) => {
    const found = span(comment);

    return found?.side === column && found.end === line;
  });
}

/// What Gerrit holds on one place of the code.
///
/// A remark stands in the column of the version it was posted on. See
/// `roadmap/design.md` section 6.3.
function atPosted(row: Row | null, column: Side): PostedComment[] {
  const line = lineIn(row, column);
  if (!row || line === null) {
    return [];
  }
  return props.posted.filter((remark) => {
    if (remark.file !== props.diff.path || remark.line === null) {
      return false;
    }
    const placed = props.postedPlacement(remark.id);
    if (!placed || placed.lost || placed.side !== column) {
      return false;
    }
    // Under the last line of its range, as Gerrit puts it.
    return (placed.endLine ?? placed.line) === line;
  });
}

/// The lines and characters that a remark of Gerrit covers, if it covers
/// more than its line.
function postedRange(remark: PostedComment): Picked | null {
  if (remark.file !== props.diff.path || remark.line === null) {
    return null;
  }
  const placed = props.postedPlacement(remark.id);
  if (!placed || placed.lost || placed.line === null) {
    return null;
  }
  const end = Math.max(placed.line, placed.endLine ?? placed.line);
  if (end === placed.line && placed.startChar === undefined) {
    return null;
  }
  return {
    side: placed.side,
    start: placed.line,
    end,
    startChar: placed.startChar,
    endChar: placed.endChar,
  };
}

/// The lines a comment covers in the patch set being read.
///
/// The card sits under the last of them, the way it reads: the remark comes
/// after what it is about.
function span(comment: Comment): { side: Side; start: number; end: number } | null {
  const anchor = comment.anchor;
  if (anchor?.file !== props.diff.path || anchor.startLine === null) {
    return null;
  }
  const placed = props.placement(comment.id);
  if (placed?.lost) {
    return null;
  }
  const start = placed?.line ?? anchor.startLine;
  const end = placed?.endLine ?? anchor.endLine ?? start;

  // A remark of the version on the left stands in its column.
  return { side: placed?.side ?? anchor.side, start, end: Math.max(start, end) };
}

/// Every range drawn on the code: the one the keyboard is picking, and the
/// ones the comments of this file cover.
///
/// A range picked with the mouse is not drawn. The browser draws it already,
/// as the selection, and repainting the rows under a selection replaces the
/// text nodes it is anchored on: an end that loses its node falls back to
/// the start of the line, and the selection spreads to the whole lines.
const drawn = computed<Picked[]>(() => {
  const out: Picked[] = picked.value && choosing.value ? [picked.value] : [];
  out.push(...covered.values());

  for (const comment of props.comments) {
    const found = span(comment);
    if (found && (found.end > found.start || comment.anchor?.startChar !== null)) {
      out.push({
        ...found,
        startChar: comment.anchor?.startChar ?? undefined,
        endChar: comment.anchor?.endChar ?? undefined,
      });
    }
  }
  for (const remark of props.posted) {
    const range = postedRange(remark);
    if (range) {
      out.push(range);
    }
  }
  return out;
});

/// The part of one row that a range covers, if any.
///
/// `column` is the side the cell stands in. A context line is drawn in both
/// columns of the side by side view, and only the column that owns the side
/// of the range carries the mark.
function markOf(row: Row | null, column: Side): Mark | undefined {
  const line = lineIn(row, column);
  if (!row || line === null) {
    return undefined;
  }
  const range = drawn.value.find((r) => r.side === column && r.start <= line && line <= r.end);
  if (!range) {
    return undefined;
  }

  const length = row.text.length;
  const from = line === range.start ? (range.startChar ?? 0) : 0;
  const to = line === range.end ? (range.endChar ?? length) : length;

  return { start: from, end: Math.max(to, from) };
}

/// The unified view has one code cell per row. A range on either side of the
/// file marks it, because both sides are drawn there.
function markRow(row: Row | null): Mark | undefined {
  return markOf(row, 'new') ?? markOf(row, 'old');
}

/// A row that carries a comment, or an open box, gets its own row underneath
/// so the code above it stays aligned with the other side.
function talkative(row: Row | null, column: Side): boolean {
  return (
    row !== null &&
    (at(row, column).length > 0 || atPosted(row, column).length > 0 || opening(row, column))
  );
}

/// The same, for the unified view, where one row carries both sides.
function speaks(row: Row): boolean {
  return columnsOf(row).some((column) => talkative(row, column));
}

/// The line the keyboard is on, as `side:line`.
const cursor = ref<string | null>(null);

/// Every row the reader can walk, in the order they are drawn.
const walkable = computed<Row[]>(() => {
  const out: Row[] = [];
  for (const block of blocks.value) {
    if (block.kind === 'gap') {
      out.push(...rowsOf(block.gap));
    } else if (block.hunk) {
      out.push(...block.hunk.rows);
    }
  }
  return out;
});

function place(row: Row | undefined) {
  if (!row) {
    return;
  }
  cursor.value = key(row);
  void nextTick(() => {
    document.querySelector('.row-cursor')?.scrollIntoView({ block: 'center' });
  });
}

/// One line down or up.
///
/// While the reader is choosing a range, the movement grows it from the line
/// it started on rather than leaving that line behind.
function moveLine(by: number) {
  const list = walkable.value;
  if (list.length === 0) {
    return;
  }
  const at = list.findIndex((row) => key(row) === cursor.value);

  if (!choosing.value) {
    const next = at === -1 ? 0 : Math.min(Math.max(at + by, 0), list.length - 1);
    clearPicked();
    place(list[next]);
    return;
  }

  // A range lives on one side. The other side of a changed line belongs to
  // another version of the file, so the walk steps over it.
  const side = picked.value?.side;
  let next = at + by;
  while (next >= 0 && next < list.length && sideOf(list[next]) !== side) {
    next += by;
  }
  const row = list[next];
  const line = row ? lineOf(row) : null;
  const first = origin.value;
  if (!row || line === null || first === null) {
    return;
  }
  picked.value = {
    side: sideOf(row),
    start: Math.min(first, line),
    end: Math.max(first, line),
  };
  place(row);
}

/// True while the keyboard is choosing a range, after `v`.
const choosing = ref(false);
/// The line a keyboard range started on.
const origin = ref<number | null>(null);

/// Start a range on the line the keyboard is on, or drop the one being
/// chosen. `j` and `k` then grow it, and `c` writes on it.
function startRange() {
  if (choosing.value) {
    clearPicked();
    return;
  }
  if (cursor.value === null) {
    moveLine(1);
  }
  const row = walkable.value.find((r) => key(r) === cursor.value);
  const line = row ? lineOf(row) : null;
  if (!row || line === null) {
    return;
  }
  choosing.value = true;
  origin.value = line;
  picked.value = { side: sideOf(row), start: line, end: line };
}

/// The first line of the next hunk, or of the one before.
function moveHunk(by: number) {
  const heads = blocks.value
    .filter((block) => block.kind === 'hunk')
    .map((block) => block.hunk?.rows[0])
    .filter((row): row is Row => row !== undefined);
  if (heads.length === 0) {
    return;
  }

  const list = walkable.value;
  const here = list.findIndex((row) => key(row) === cursor.value);
  const found =
    by > 0
      ? heads.find((head) => list.indexOf(head) > here)
      : [...heads].reverse().find((head) => list.indexOf(head) < here);

  place(found ?? heads[by > 0 ? heads.length - 1 : 0]);
}

/// Where a line stands in the order the file is read: its block, then its
/// place in that block.
///
/// A line that a gap still hides has a place too, so a thread on a folded
/// line has its turn in the walk.
function orderOf(side: Side, line: number): [number, number] | null {
  for (const [index, block] of blocks.value.entries()) {
    if (block.kind === 'hunk') {
      const at = block.hunk.rows.findIndex((row) => lineIn(row, side) === line);
      if (at !== -1) {
        return [index, at];
      }
      continue;
    }
    // A gap counts its lines on the new side.
    const shift = side === 'old' ? block.gap.offset : 0;
    if (line - shift >= block.gap.from && line - shift <= block.gap.to) {
      return [index, line - shift];
    }
  }
  return null;
}

function compareOrder(a: [number, number], b: [number, number]): number {
  return a[0] - b[0] || a[1] - b[1];
}

/// The threads on the lines of the file, ours and those of Gerrit, in the
/// order the file is read.
const threadsInFile = computed(() => {
  const places: { side: Side; start: number; end: number }[] = [];
  for (const comment of props.comments) {
    const at = span(comment);
    if (at) {
      places.push(at);
    }
  }
  for (const remark of props.posted) {
    const placed =
      remark.file === props.diff.path && remark.line !== null && props.postedPlacement(remark.id);
    if (placed && !placed.lost && placed.line !== null) {
      const end = Math.max(placed.line, placed.endLine ?? placed.line);
      places.push({ side: placed.side, start: placed.line, end });
    }
  }

  // A card stands under the last line of what it covers, so that line is
  // the place of the thread.
  return places
    .map((at) => ({ ...at, order: orderOf(at.side, at.end) }))
    .filter((at): at is typeof at & { order: [number, number] } => at.order !== null)
    .sort((a, b) => compareOrder(a.order, b.order));
});

/// The last line of the next thread, or of the one before.
///
/// The keyboard lands where the card stands, so the agent key asks about
/// this thread. A thread on a folded line opens its lines first.
async function moveThread(by: number) {
  const list = threadsInFile.value;
  if (list.length === 0) {
    return;
  }
  const row = walkable.value.find((r) => key(r) === cursor.value);
  const line = row ? lineOf(row) : null;
  const here = row && line !== null ? orderOf(sideOf(row), line) : null;
  const found =
    by > 0
      ? list.find((at) => here === null || compareOrder(at.order, here) > 0)
      : [...list].reverse().find((at) => here !== null && compareOrder(at.order, here) < 0);
  const goes = found ?? list[by > 0 ? list.length - 1 : 0];

  await unfold(goes.side, goes.start, goes.end);
  clearPicked();
  place(walkable.value.find((r) => lineIn(r, goes.side) === goes.end));
}

/// The box that scrolls the code.
const scroller = ref<HTMLElement | null>(null);

/// Put the keyboard on the code on the screen. This is `.` in Gerrit.
///
/// Without it, a reader who scrolled with the mouse goes back to the old
/// line at the next `j`. A keyboard that is already on the screen stays.
function cursorToScreen() {
  const code = scroller.value;
  const pane = code?.closest('.diff-pane');
  if (!code || !pane) {
    return;
  }
  // Both the code and the pane around it can scroll, and the file bar can
  // stand over the code. What is on the screen is what all three leave.
  const inner = code.getBoundingClientRect();
  const outer = pane.getBoundingClientRect();
  const bar = pane.querySelector('.file-bar')?.getBoundingClientRect();
  const top = Math.max(inner.top, outer.top, bar?.bottom ?? outer.top);
  const bottom = Math.min(inner.bottom, outer.bottom);
  const seen = (element: Element) => {
    const box = element.getBoundingClientRect();
    return box.top >= top && box.bottom <= bottom;
  };
  const now = code.querySelector('.row-cursor');
  if (now && seen(now)) {
    return;
  }

  for (const cell of code.querySelectorAll<HTMLElement>('td.code-cell[data-line]')) {
    if (!seen(cell)) {
      continue;
    }
    const side: Side = cell.dataset.side === 'old' ? 'old' : 'new';
    const line = Number(cell.dataset.line);
    const row = walkable.value.find((r) => lineIn(r, side) === line);
    if (row) {
      clearPicked();
      cursor.value = key(row);
      return;
    }
  }
}

/// Write on what is picked, or on the line the keyboard is on.
function commentHere() {
  if (props.readOnly) {
    return;
  }
  if (picked.value) {
    writeOnPicked();
    return;
  }

  if (cursor.value === null) {
    moveLine(1);
  }
  if (cursor.value !== null) {
    openBox(cursor.value);
  }
}

/// The open thread whose card stands under the line of the cursor, for a
/// key that asks the agent about it. The first one when there are several.
function threadHere(): string | null {
  const place = cursor.value;
  if (place === null) {
    return null;
  }
  const [side, line] = place.split(':');
  const found = props.comments.find((comment) => {
    const at = span(comment);
    return !comment.done && at?.side === side && String(at.end) === line;
  });
  return found?.id ?? null;
}

/// Open the box under the last line of the range.
function writeOnPicked() {
  if (!picked.value) {
    return;
  }
  offer.value = null;
  openBox(`${picked.value.side}:${picked.value.end}`, picked.value);
  window.getSelection()?.removeAllRanges();
}

/// Show the lines a remark covers, and put the keyboard on the first one.
/// This is how the list of comments arrives at the place a remark speaks of.
async function revealLines(side: Side, start: number, end: number) {
  await unfold(side, start, end);
  const row = walkable.value.find((r) => lineIn(r, side) === start);
  if (row) {
    clearPicked();
    place(row);
  }
}

/// How many lines past a remark a fold opens, as many as `git diff` shows
/// around a change.
const AROUND = 3;

/// Open what the gaps still hide of a range, down to its last line, because
/// the card stands under that line.
///
/// A gap keeps one closed run, so the run opens from its nearer end.
async function unfold(side: Side, start: number, end: number) {
  for (const block of blocks.value) {
    if (block.kind !== 'gap' || isOpen(block.gap)) {
      continue;
    }
    // A gap counts its lines on the new side.
    const shift = side === 'old' ? block.gap.offset : 0;
    const closed = rest(block.gap);
    const from = Math.max(start - shift, closed.from);
    const to = Math.min(end - shift, closed.to);
    if (from > to) {
      continue;
    }

    if (from - closed.from <= closed.to - to) {
      await open(block.gap, closed.from, Math.min(to + AROUND, closed.to));
    } else {
      await open(block.gap, Math.max(from - AROUND, closed.from), closed.to);
    }
  }
}

defineExpose({
  moveLine,
  moveHunk,
  moveThread,
  cursorToScreen,
  commentHere,
  threadHere,
  startRange,
  clearPicked,
  revealLines,
  toggleContext,
  foldThreads,
});

/// True while the reader holds a selection that starts in the code.
///
/// A selection elsewhere on the page, in a remark box or in the series, is
/// none of the concern of the rows.
function selectionStands(): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
    return false;
  }

  return cellOf(selection.getRangeAt(0).startContainer) !== null;
}

/// What the reader selected with the mouse, as lines and characters.
///
/// The cells carry the line they hold, so a selection in the page is read
/// back from the DOM rather than guessed from coordinates.
function fromSelection(): Picked | null {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
    return null;
  }
  const range = selection.getRangeAt(0);
  const head = cellOf(range.startContainer);
  const tail = cellOf(range.endContainer);
  if (!head || !tail || head.side !== tail.side) {
    return null;
  }

  const startChar = charOffset(head.cell, range.startContainer, range.startOffset);
  const endChar = charOffset(tail.cell, range.endContainer, range.endOffset);
  const forward = head.line < tail.line || (head.line === tail.line && startChar <= endChar);
  const first = forward ? head : tail;
  const last = forward ? tail : head;

  return {
    side: first.side,
    start: first.line,
    end: last.line,
    startChar: forward ? startChar : endChar,
    endChar: forward ? endChar : startChar,
  };
}

/// The code cell a node sits in, and the line it holds.
function cellOf(node: Node): { cell: HTMLElement; side: Side; line: number } | null {
  const start = node instanceof HTMLElement ? node : node.parentElement;
  const cell = start?.closest<HTMLElement>('td.code-cell[data-line]');
  const line = Number(cell?.dataset.line);
  const side = cell?.dataset.side;
  if (!cell || !Number.isFinite(line) || (side !== 'old' && side !== 'new')) {
    return null;
  }
  return { cell, side, line };
}

/// How many UTF-16 units of the cell come before a point in it.
function charOffset(cell: HTMLElement, node: Node, offset: number): number {
  const walker = document.createTreeWalker(cell, NodeFilter.SHOW_TEXT);
  let count = 0;

  while (walker.nextNode()) {
    const text = walker.currentNode;
    if (text === node) {
      return count + offset;
    }
    count += text.textContent?.length ?? 0;
  }
  // The point is not in a text node of this cell: the whole cell, then.
  return node === cell && offset === 0 ? 0 : count;
}

/// Follow the pointer over the code, and light the word it stands on.
///
/// A pointer on no word keeps the light: the reader is on the way to the
/// scroll bar or the wheel, not choosing a new word. A new word lights only
/// once the pointer rests on it.
function onMove(event: MouseEvent) {
  // Not while a button is down: the reader is dragging a selection, and a
  // word that lights under the drag fights what is being picked.
  if (event.buttons !== 0) {
    return;
  }

  // Not while a selection stands either. Lighting a word splits the line it
  // is on into other spans, and the browser paints a selection from the
  // spans it was made on: the part the new span took would lose its blue,
  // and a selection over several rows would go altogether. The selection is
  // what the reader is holding, so it wins over the word.
  if (selectionStands()) {
    return;
  }

  // On the text and nothing else. A piece of a line is a span that hugs its
  // text, so the room left at the end of a row is the cell around them.
  const on = event.target as HTMLElement | null;
  const onCode =
    on?.tagName === 'SPAN' &&
    !on.classList.contains('no-newline') &&
    on.closest('td.code-cell[data-line]') !== null;

  hover(onCode ? wordUnder(event.clientX, event.clientY) : null);
}

/// The word at a point of the window, or null when the point is on none.
///
/// The line comes from the row rather than from the cell: a cell carries the
/// marker of a missing newline too, and that is not code.
function wordUnder(x: number, y: number): string | null {
  const caret = caretAt(x, y);
  const found = caret ? cellOf(caret.node) : null;
  if (!caret || !found) {
    return null;
  }
  // The cell says which version its number belongs to, so the row is the one
  // that holds that number in that version. A context line stands in both,
  // and the left column of it says the old side.
  const row = walkable.value.find((r) => lineIn(r, found.side) === found.line);

  return row ? wordAt(row.text, charOffset(found.cell, caret.node, caret.offset)) : null;
}

/// Where a point of the window falls in the text. Two names for one thing:
/// the standard one, and the one WebKit shipped before it.
function caretAt(x: number, y: number): { node: Node; offset: number } | null {
  if (document.caretPositionFromPoint) {
    const found = document.caretPositionFromPoint(x, y);

    return found ? { node: found.offsetNode, offset: found.offset } : null;
  }
  const range = document.caretRangeFromPoint?.(x, y);

  return range ? { node: range.startContainer, offset: range.startOffset } : null;
}

/// A selection in the code offers to become a comment.
function onSelect(event: MouseEvent) {
  // A click inside a comment row is not a click on the code. Saving a box
  // is one of those, and it must change nothing under it.
  const from = event.target as HTMLElement | null;
  if (from?.closest('tr.talk, .offer')) {
    return;
  }

  const found = fromSelection();
  if (found) {
    picked.value = found;
    origin.value = found.start;
    // The mouse took over from `v`, and its pick must not be drawn either.
    choosing.value = false;
    // At the right edge of the pane, on the line the reader stopped on.
    // Under the pointer it would take the right click that was meant for
    // the selection, and the menu of a button carries no Copy.
    const pane = (event.currentTarget as HTMLElement).getBoundingClientRect();
    offer.value = { x: pane.right - 10, y: event.clientY };
    return;
  }

  // A plain click puts the keyboard on the line, so `c` writes there. No
  // scrolling: the reader is looking at the line already.
  clearPicked();
  const cell = cellOf(event.target as Node);
  if (cell) {
    cursor.value = `${cell.side}:${cell.line}`;
  }
}

function clearPicked() {
  picked.value = null;
  offer.value = null;
  origin.value = null;
  choosing.value = false;
}

function onCursor(row: Row | null): boolean {
  return row !== null && cursor.value === key(row);
}

function write(row: Row | null, column: Side, body: string, ask = false, gerrit = false) {
  const line = lineIn(row, column);
  if (!row || line === null) {
    return;
  }
  const at = keyIn(row, column);
  const range = covered.get(at) ?? null;

  emit('add', {
    scope: range ? 'range' : 'line',
    file: props.diff.path,
    side: column,
    startLine: range ? range.start : line,
    endLine: range ? range.end : line,
    startChar: range?.startChar,
    endChar: range?.endChar,
    body,
    ask,
    gerrit: gerrit ? {} : undefined,
  });
  closeBox(at);
  clearPicked();
}

/// What Gerrit holds about this file rather than about a line of it.
const loosePosted = computed(() =>
  props.posted.filter((remark) => remark.line === null && remark.file === props.diff.path),
);

/// Where a remark stands when this version has no line for it.
///
/// A remark belongs on its line, the way Gerrit puts it. Without the line,
/// the file it was written on is the nearest true place, and without the
/// file, the change is. It is never a list off to one side.
function strandedOn(file: string | null | undefined): 'file' | 'change' | null {
  if (file === null || file === undefined) {
    return 'change';
  }
  if (file === props.diff.path) {
    return 'file';
  }
  return props.paths.includes(file) ? null : 'change';
}

/// The stranded remarks this file carries, and the ones the change carries
/// because the file they name is not in it any more.
const strandedHere = computed(() =>
  props.stranded.filter((comment) => strandedOn(comment.anchor?.file) === 'file'),
);
const strandedOnChange = computed(() =>
  props.stranded.filter((comment) => strandedOn(comment.anchor?.file) === 'change'),
);
const postedHere = computed(() =>
  props.postedStranded.filter((remark) => strandedOn(remark.file) === 'file'),
);
const postedOnChange = computed(() =>
  props.postedStranded.filter((remark) => strandedOn(remark.file) === 'change'),
);

function writeAboutFile(body: string, ask = false, gerrit = false) {
  emit('add', {
    scope: 'file',
    file: props.diff.path,
    side: 'new',
    body,
    ask,
    gerrit: gerrit ? {} : undefined,
  });
  aboutFile.value = false;
}

/// Where an unfinished remark on this place is kept.
function draftAt(row: Row | null, column: Side): string {
  return slot(props.changeKey, props.diff.path, keyIn(row, column));
}

/// What the box says it is about. The old side says which version it means,
/// because a context line stands in both.
function boxLabel(row: Row | null, column: Side): string {
  const range = covered.get(keyIn(row, column));
  const when = column === 'old' ? ', before the change' : '';
  const part = range && cuts(range) ? 'a part of ' : '';

  if (range && range.end > range.start) {
    return `A remark about ${part}lines ${range.start} to ${range.end}${when}`;
  }
  return `A remark about ${part}this line${when}`;
}

/// Whether the range opens or closes inside a line rather than on its ends.
///
/// A mouse selection of whole lines still carries characters, 0 to the
/// length of the last line, and that is not a part of anything.
function cuts(range: Picked): boolean {
  if (range.startChar === undefined && range.endChar === undefined) {
    return false;
  }
  // The side is the column the reader selected in, so a context line is
  // found by the line that column holds.
  const last = walkable.value.find((r) => lineIn(r, range.side) === range.end);
  const length = last?.text.length ?? 0;
  return (range.startChar ?? 0) > 0 || (range.endChar ?? length) < length;
}

/// What the floating button offers to write on.
const offerLabel = computed(() => {
  const range = picked.value;
  if (!range || range.end === range.start) {
    return 'Comment on this';
  }
  const count = range.end - range.start + 1;
  return cuts(range) ? `Comment on part of ${count} lines` : `Comment on ${count} lines`;
});

function toggle(row: Row | null, column: Side) {
  if (!row || props.readOnly || lineIn(row, column) === null) {
    return;
  }
  const at = keyIn(row, column);

  if (opening(row, column)) {
    closeBox(at);
  } else {
    openBox(at);
  }
}
</script>

<template>
  <div ref="pane" class="diff-pane" @scroll="onScroll">
    <header ref="bar" class="file-bar">
      <div class="file-name">
        <h2>
          <span v-if="diff.oldPath" class="from">{{ diff.oldPath }} →</span>
          {{ label(diff.path) }}
        </h2>
        <p class="file-facts">
          {{ diff.status }}
          <span v-if="diff.language"> · {{ diff.language }}</span>
          · <span class="added">+{{ diff.added }}</span>
          <span class="removed">−{{ diff.removed }}</span>
        </p>
      </div>

      <span class="bar-actions">
        <!-- A version that is not the newest is history. A remark written
           here would be anchored on the newest one, at the line numbers of
           this one, which is a remark on a line nobody chose. -->
        <span v-if="readOnly" class="tag">reading an older version</span>
        <!-- The colors leave when the table grows past what a browser paints
           in a reasonable time. Said in the bar, which stays on screen: a
           reader who just opened a gap is at the top of it. -->
        <span v-if="plain" class="tag" title="Fold the context back to read it in color">
          shown without color
        </span>
        <!-- A remark about the whole change goes on the commit message,
           which is a file like any other. Gerrit has no useful place for one
           either, and that convention is what a session already reads. -->
        <button v-if="!readOnly" type="button" class="chip" @click="aboutFile = !aboutFile">
          {{ isHome ? 'Comment on the change' : 'Comment on the file' }}
        </button>
        <button
          v-if="diff.rendered || drawable || page"
          type="button"
          class="chip"
          :aria-pressed="rendered"
          @click="rendered = !rendered"
        >
          {{ rendered ? 'Hide rendered' : 'Show rendered' }}
        </button>
        <!-- Who wrote the code the change works on, the way Gerrit shows
           it. The message has no history to read. -->
        <button
          v-if="!isMessage"
          type="button"
          class="chip"
          :aria-pressed="blame !== null"
          :aria-busy="blame !== null && blameBusy"
          title="Show who wrote each line on the left (b)"
          @click="emit('update:blame')"
        >
          {{ blame !== null && blameBusy ? 'Loading blame…' : 'Blame' }}
        </button>
        <button
          type="button"
          class="chip"
          :aria-pressed="split"
          @click="emit('update:split', !split)"
        >
          {{ split ? 'Unified' : 'Side by side' }}
        </button>
      </span>
    </header>

    <div
      ref="body"
      class="diff-body"
      :class="{ beside }"
      :style="
        beside
          ? {
              gridTemplateColumns: `minmax(0, 1fr) ${RENDERED_SPLIT}px ${(renderedShare * 100).toFixed(2)}%`,
            }
          : undefined
      "
    >
      <div class="diff-main">
        <!-- A file with no diff still carries its remarks. -->
        <section
          v-if="(diff.binary || diff.hunks.length === 0) && opensWithRemarks"
          class="no-diff"
        >
          <PostedCard
            v-for="remark in postedBeforeFirstLine"
            :key="remark.id"
            :comment="remark"
            :stranded="remark.line !== null"
          />
          <CommentCard
            v-for="comment in beforeFirstLine"
            :key="comment.id"
            :comment="comment"
            :at="currentSha"
            :sets="sets"
            :stranded="comment.scope !== 'file' && comment.scope !== 'change'"
            :read-only="readOnly"
            @edit="(id, body) => emit('edit', id, body)"
            @remove="(id) => emit('remove', id)"
          />
          <CommentBox
            v-if="aboutFile"
            :label="isHome ? 'A remark about the change' : 'A remark about the file'"
            askable
            remark
            @save="(body, ask, gerrit) => writeAboutFile(body, ask, gerrit)"
            @cancel="aboutFile = false"
          />
        </section>

        <p v-if="modeChange(diff)" class="note mode-change">{{ modeChange(diff) }}.</p>

        <ImageView v-if="diff.binary && diff.preview === 'image'" :diff="diff" :url="drawnUrl" />

        <p v-else-if="diff.binary" class="note">A binary file has no diff to read.</p>

        <p v-else-if="diff.hunks.length === 0" class="note">Nothing changed inside this file.</p>

        <div
          v-else
          ref="scroller"
          class="diff-scroll"
          @mousedown="onDown"
          @mouseup="onSelect"
          @mousemove="onMove"
          @mouseleave="hover(null)"
        >
          <table v-if="split" class="code" :class="[wraps ? '' : 'nowrap', only]">
            <colgroup>
              <col v-if="blame" class="blame-col" />
              <col class="gut" />
              <col />
              <col class="gut" />
              <col />
            </colgroup>
            <!-- Before the first line, the way Gerrit puts a remark about a
           file above line 1: a band of its own took the top of every
           screen, on every file, whether it held anything or not. -->
            <tbody v-if="opensWithRemarks">
              <tr class="talk">
                <td :colspan="4 + extra">
                  <PostedCard
                    v-for="remark in postedBeforeFirstLine"
                    :key="remark.id"
                    :comment="remark"
                    :stranded="remark.line !== null"
                  />
                  <CommentCard
                    v-for="comment in beforeFirstLine"
                    :key="comment.id"
                    :comment="comment"
                    :at="currentSha"
                    :sets="sets"
                    :stranded="comment.scope !== 'file' && comment.scope !== 'change'"
                    :read-only="readOnly"
                    @edit="(id, body) => emit('edit', id, body)"
                    @remove="(id) => emit('remove', id)"
                  />
                  <CommentBox
                    v-if="aboutFile"
                    :label="isHome ? 'A remark about the change' : 'A remark about the file'"
                    askable
                    remark
                    @save="(body, ask, gerrit) => writeAboutFile(body, ask, gerrit)"
                    @cancel="aboutFile = false"
                  />
                </td>
              </tr>
            </tbody>
            <tbody v-for="(block, b) in blocks" :key="b">
              <template v-if="block.kind === 'gap'">
                <template v-for="row in rowsBefore(block.gap)" :key="`ga${row.newLine}`">
                  <tr :class="onCursor(row) ? 'row-cursor' : ''">
                    <BlameCell
                      v-if="blame"
                      :line="row.oldLine"
                      :lines="blame"
                      :target="blameTarget"
                      :waiting="blameBusy"
                      @open="(at) => emit('open-blame', at)"
                      @peek="peek"
                      @leave="peeking = null"
                    />
                    <DiffRow
                      :row="row"
                      side="old"
                      :mark="markOf(row, 'old')"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'old')"
                    />
                    <DiffRow
                      :row="row"
                      side="new"
                      :mark="markOf(row, 'new')"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'new')"
                    />
                  </tr>
                  <tr v-if="talkative(row, 'old') || talkative(row, 'new')" class="talk">
                    <td v-if="blame" class="blame" />
                    <td colspan="2">
                      <CommentCell
                        :comments="at(row, 'old')"
                        :posted="atPosted(row, 'old')"
                        :writing="opening(row, 'old')"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, 'old')"
                        :label="boxLabel(row, 'old')"
                        side="old"
                        @save="(body, ask, gerrit) => write(row, 'old', body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, 'old'))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                    <td colspan="2">
                      <CommentCell
                        :comments="at(row, 'new')"
                        :posted="atPosted(row, 'new')"
                        :writing="opening(row, 'new')"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, 'new')"
                        :label="boxLabel(row, 'new')"
                        side="new"
                        @save="(body, ask, gerrit) => write(row, 'new', body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, 'new'))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                  </tr>
                </template>
                <ContextBar
                  v-if="!isOpen(block.gap)"
                  :from="rest(block.gap).from"
                  :to="rest(block.gap).to"
                  :columns="4 + extra"
                  :busy="loading"
                  @open="(from, to) => open(block.gap, from, to)"
                />
                <template v-for="row in rowsAfter(block.gap)" :key="`gb${row.newLine}`">
                  <tr :class="onCursor(row) ? 'row-cursor' : ''">
                    <BlameCell
                      v-if="blame"
                      :line="row.oldLine"
                      :lines="blame"
                      :target="blameTarget"
                      :waiting="blameBusy"
                      @open="(at) => emit('open-blame', at)"
                      @peek="peek"
                      @leave="peeking = null"
                    />
                    <DiffRow
                      :row="row"
                      side="old"
                      :mark="markOf(row, 'old')"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'old')"
                    />
                    <DiffRow
                      :row="row"
                      side="new"
                      :mark="markOf(row, 'new')"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'new')"
                    />
                  </tr>
                  <tr v-if="talkative(row, 'old') || talkative(row, 'new')" class="talk">
                    <td v-if="blame" class="blame" />
                    <td colspan="2">
                      <CommentCell
                        :comments="at(row, 'old')"
                        :posted="atPosted(row, 'old')"
                        :writing="opening(row, 'old')"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, 'old')"
                        :label="boxLabel(row, 'old')"
                        side="old"
                        @save="(body, ask, gerrit) => write(row, 'old', body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, 'old'))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                    <td colspan="2">
                      <CommentCell
                        :comments="at(row, 'new')"
                        :posted="atPosted(row, 'new')"
                        :writing="opening(row, 'new')"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, 'new')"
                        :label="boxLabel(row, 'new')"
                        side="new"
                        @save="(body, ask, gerrit) => write(row, 'new', body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, 'new'))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                  </tr>
                </template>
              </template>

              <template v-for="(pair, p) in pairs(block.hunk?.rows ?? [])" v-else :key="p">
                <!-- A comment sits under the side it was written on, not across
               both, so the two columns keep meaning what they mean. -->
                <tr :class="onCursor(pair.left) || onCursor(pair.right) ? 'row-cursor' : ''">
                  <BlameCell
                    v-if="blame"
                    :line="pair.left?.oldLine ?? null"
                    :lines="blame"
                    :target="blameTarget"
                    :waiting="blameBusy"
                    @open="(at) => emit('open-blame', at)"
                    @peek="peek"
                    @leave="peeking = null"
                  />
                  <DiffRow
                    :row="pair.left"
                    side="old"
                    :mark="markOf(pair.left, 'old')"
                    :commentable="!readOnly"
                    @comment="toggle(pair.left, 'old')"
                  />
                  <DiffRow
                    :row="pair.right"
                    side="new"
                    :mark="markOf(pair.right, 'new')"
                    :commentable="!readOnly"
                    @comment="toggle(pair.right, 'new')"
                  />
                </tr>
                <tr v-if="talkative(pair.left, 'old') || talkative(pair.right, 'new')" class="talk">
                  <td v-if="blame" class="blame" />
                  <td colspan="2">
                    <CommentCell
                      :comments="at(pair.left, 'old')"
                      :posted="atPosted(pair.left, 'old')"
                      :writing="opening(pair.left, 'old')"
                      :at="currentSha"
                      :sets="sets"
                      :read-only="readOnly"
                      :draft="draftAt(pair.left, 'old')"
                      :label="boxLabel(pair.left, 'old')"
                      side="old"
                      @save="(body, ask, gerrit) => write(pair.left, 'old', body, ask, gerrit)"
                      @cancel="closeBox(keyIn(pair.left, 'old'))"
                      @edit="(id, body) => emit('edit', id, body)"
                      @remove="(id) => emit('remove', id)"
                    />
                  </td>
                  <td colspan="2">
                    <CommentCell
                      :comments="at(pair.right, 'new')"
                      :posted="atPosted(pair.right, 'new')"
                      :writing="opening(pair.right, 'new')"
                      :at="currentSha"
                      :sets="sets"
                      :read-only="readOnly"
                      :draft="draftAt(pair.right, 'new')"
                      :label="boxLabel(pair.right, 'new')"
                      side="new"
                      @save="(body, ask, gerrit) => write(pair.right, 'new', body, ask, gerrit)"
                      @cancel="closeBox(keyIn(pair.right, 'new'))"
                      @edit="(id, body) => emit('edit', id, body)"
                      @remove="(id) => emit('remove', id)"
                    />
                  </td>
                </tr>
              </template>
            </tbody>
          </table>

          <table v-else class="code" :class="[wraps ? '' : 'nowrap', only]">
            <colgroup>
              <col v-if="blame" class="blame-col" />
              <col class="gut" />
              <col class="gut" />
              <col />
            </colgroup>
            <!-- Before the first line, the way Gerrit puts a remark about a
           file above line 1: a band of its own took the top of every
           screen, on every file, whether it held anything or not. -->
            <tbody v-if="opensWithRemarks">
              <tr class="talk">
                <td :colspan="3 + extra">
                  <PostedCard
                    v-for="remark in postedBeforeFirstLine"
                    :key="remark.id"
                    :comment="remark"
                    :stranded="remark.line !== null"
                  />
                  <CommentCard
                    v-for="comment in beforeFirstLine"
                    :key="comment.id"
                    :comment="comment"
                    :at="currentSha"
                    :sets="sets"
                    :stranded="comment.scope !== 'file' && comment.scope !== 'change'"
                    :read-only="readOnly"
                    @edit="(id, body) => emit('edit', id, body)"
                    @remove="(id) => emit('remove', id)"
                  />
                  <CommentBox
                    v-if="aboutFile"
                    :label="isHome ? 'A remark about the change' : 'A remark about the file'"
                    askable
                    remark
                    @save="(body, ask, gerrit) => writeAboutFile(body, ask, gerrit)"
                    @cancel="aboutFile = false"
                  />
                </td>
              </tr>
            </tbody>
            <tbody v-for="(block, b) in blocks" :key="b">
              <template v-if="block.kind === 'gap'">
                <template v-for="row in rowsBefore(block.gap)" :key="`ga${row.newLine}`">
                  <tr :class="onCursor(row) ? 'row-cursor' : ''">
                    <BlameCell
                      v-if="blame"
                      :line="row.oldLine"
                      :lines="blame"
                      :target="blameTarget"
                      :waiting="blameBusy"
                      @open="(at) => emit('open-blame', at)"
                      @peek="peek"
                      @leave="peeking = null"
                    />
                    <td
                      class="gutter"
                      :class="[
                        `gutter-${row.kind}`,
                        row.oldLine !== null && !readOnly ? 'gutter-comment' : '',
                      ]"
                      :title="
                        row.oldLine !== null && !readOnly
                          ? 'Comment on this line, before the change'
                          : undefined
                      "
                      data-column="old"
                      @click="toggle(row, 'old')"
                    >
                      {{ row.oldLine ?? '' }}
                    </td>
                    <DiffRow
                      :row="row"
                      side="new"
                      :mark="markRow(row)"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'new')"
                    />
                  </tr>
                  <tr v-if="speaks(row)" class="talk">
                    <td v-if="blame" class="blame" />
                    <td colspan="3">
                      <CommentCell
                        v-for="column in columnsOf(row)"
                        :key="column"
                        :comments="at(row, column)"
                        :posted="atPosted(row, column)"
                        :writing="opening(row, column)"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, column)"
                        :label="boxLabel(row, column)"
                        :side="column"
                        @save="(body, ask, gerrit) => write(row, column, body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, column))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                  </tr>
                </template>
                <ContextBar
                  v-if="!isOpen(block.gap)"
                  :from="rest(block.gap).from"
                  :to="rest(block.gap).to"
                  :columns="3 + extra"
                  :busy="loading"
                  @open="(from, to) => open(block.gap, from, to)"
                />
                <template v-for="row in rowsAfter(block.gap)" :key="`gb${row.newLine}`">
                  <tr :class="onCursor(row) ? 'row-cursor' : ''">
                    <BlameCell
                      v-if="blame"
                      :line="row.oldLine"
                      :lines="blame"
                      :target="blameTarget"
                      :waiting="blameBusy"
                      @open="(at) => emit('open-blame', at)"
                      @peek="peek"
                      @leave="peeking = null"
                    />
                    <td
                      class="gutter"
                      :class="[
                        `gutter-${row.kind}`,
                        row.oldLine !== null && !readOnly ? 'gutter-comment' : '',
                      ]"
                      :title="
                        row.oldLine !== null && !readOnly
                          ? 'Comment on this line, before the change'
                          : undefined
                      "
                      data-column="old"
                      @click="toggle(row, 'old')"
                    >
                      {{ row.oldLine ?? '' }}
                    </td>
                    <DiffRow
                      :row="row"
                      side="new"
                      :mark="markRow(row)"
                      :commentable="!readOnly"
                      @comment="toggle(row, 'new')"
                    />
                  </tr>
                  <tr v-if="speaks(row)" class="talk">
                    <td v-if="blame" class="blame" />
                    <td colspan="3">
                      <CommentCell
                        v-for="column in columnsOf(row)"
                        :key="column"
                        :comments="at(row, column)"
                        :posted="atPosted(row, column)"
                        :writing="opening(row, column)"
                        :at="currentSha"
                        :sets="sets"
                        :read-only="readOnly"
                        :draft="draftAt(row, column)"
                        :label="boxLabel(row, column)"
                        :side="column"
                        @save="(body, ask, gerrit) => write(row, column, body, ask, gerrit)"
                        @cancel="closeBox(keyIn(row, column))"
                        @edit="(id, body) => emit('edit', id, body)"
                        @remove="(id) => emit('remove', id)"
                      />
                    </td>
                  </tr>
                </template>
              </template>

              <template v-for="(row, r) in block.hunk?.rows ?? []" v-else :key="r">
                <tr :class="onCursor(row) ? 'row-cursor' : ''">
                  <BlameCell
                    v-if="blame"
                    :line="row.oldLine"
                    :lines="blame"
                    :target="blameTarget"
                    :waiting="blameBusy"
                    @open="(at) => emit('open-blame', at)"
                    @peek="peek"
                    @leave="peeking = null"
                  />
                  <td
                    class="gutter"
                    :class="[
                      `gutter-${row.kind}`,
                      row.oldLine !== null && !readOnly ? 'gutter-comment' : '',
                    ]"
                    :title="
                      row.oldLine !== null && !readOnly
                        ? 'Comment on this line, before the change'
                        : undefined
                    "
                    data-column="old"
                    @click="toggle(row, 'old')"
                  >
                    {{ row.oldLine ?? '' }}
                  </td>
                  <DiffRow
                    :row="row"
                    side="new"
                    :mark="markRow(row)"
                    :commentable="!readOnly"
                    @comment="toggle(row, 'new')"
                  />
                </tr>
                <tr v-if="speaks(row)" class="talk">
                  <td v-if="blame" class="blame" />
                  <td colspan="3">
                    <CommentCell
                      v-for="column in columnsOf(row)"
                      :key="column"
                      :comments="at(row, column)"
                      :posted="atPosted(row, column)"
                      :writing="opening(row, column)"
                      :at="currentSha"
                      :sets="sets"
                      :read-only="readOnly"
                      :draft="draftAt(row, column)"
                      :label="boxLabel(row, column)"
                      :side="column"
                      @save="(body, ask, gerrit) => write(row, column, body, ask, gerrit)"
                      @cancel="closeBox(keyIn(row, column))"
                      @edit="(id, body) => emit('edit', id, body)"
                      @remove="(id) => emit('remove', id)"
                    />
                  </td>
                </tr>
              </template>
            </tbody>
          </table>
        </div>
      </div>

      <PaneSplit
        v-if="beside"
        direction="vertical"
        label="Make the rendered file wider or narrower"
        class="rendered-split"
        :style="{ top: `${paneTop}px`, height: `${paneHeight}px` }"
        @move="widenRendered"
        @done="keepRenderedShare"
      />

      <aside
        v-if="beside && drawable"
        class="rendered-pane"
        aria-label="The image, drawn"
        :style="{ top: `${paneTop}px`, height: `${paneHeight}px` }"
      >
        <ImageView :diff="diff" :url="drawnUrl" />
      </aside>

      <!-- The frame has no allow-scripts and no allow-same-origin, and the
           server sends a policy that lets no request out. -->
      <aside
        v-else-if="beside && page"
        class="rendered-pane page-pane"
        aria-label="The page, drawn"
        :style="{ top: `${paneTop}px`, height: `${paneHeight}px` }"
      >
        <p class="note warn">
          Drawn without scripts and without network. Styles, images and fonts from other files do
          not load, so the page can look different in a browser.
        </p>
        <iframe sandbox="" :src="drawnUrl(diff.path)" :title="`${diff.path}, drawn`" />
      </aside>

      <RenderedView
        v-else-if="beside"
        ref="renderedView"
        :diff="diff"
        :load="loadRendered"
        :image-url="drawnUrl"
        :style="{ top: `${paneTop}px`, height: `${paneHeight}px` }"
        @ready="follow"
        @lead="lead"
        @reveal="(side, line) => revealLines(side, line, line)"
      />
    </div>

    <button
      v-if="offer && picked && !readOnly"
      type="button"
      class="offer"
      :style="{ left: `${offer.x}px`, top: `${offer.y + 12}px` }"
      @click="writeOnPicked"
    >
      {{ offerLabel }}
    </button>

    <BlameTip v-if="peeking" :at="peeking.at" :cell="peeking.cell" :action="peekAction" />

    <p v-if="capped" role="status" class="note warn">
      This file is very large. {{ total - MAX_ROWS }} rows are not shown, because building them
      costs more than reading them.
    </p>
  </div>
</template>
