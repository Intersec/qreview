// What the interface knows: the series, the change being read, its files,
// and the diff of the file being read.

import { defineStore } from 'pinia';
import { computed, ref, watch, type Ref } from 'vue';
import { api, serverGone } from '@/api/client';
import { byLine, type BlameTarget } from '@/diff/blame';
import { Catchup } from '@/diff/catchup';
import { COMMIT_MSG, readable } from '@/diff/paths';
import { moveDrafts } from '@/diff/drafts';
import { askLeave, tell } from '@/notify';
import {
  GERRIT_PARENT,
  awaitsAgent,
  isBlocked,
  lastWord,
  repliesBy,
  resolvesHere,
} from '@/diff/threads';
import { isCurrent, open, rounds, toHandle } from '@/diff/versions';
import type { Place } from '@/place';
import { threadsByFile } from '@/remarks';
import type {
  AgentTask,
  ProcessState,
  Anchor,
  Blame,
  ChangeComments,
  ChangeThreads,
  GerritThread,
  SentState,
  Comment,
  Config,
  EditComment,
  FileDiff,
  FileEntry,
  MergeListItem,
  GerritChange,
  NewComment,
  PatchSet,
  Placed,
  Posted,
  PostedComment,
  Release,
  Review,
  View,
  Series,
  Side,
  StoreEvent,
  GerritStatus,
  Sent,
} from '@/api/types';

/// The settings the server reads when it builds a diff. A change to one of
/// these means the file list and the diff must be read again; a change to
/// anything else is the browser's business alone.
const SERVER_SIDE = ['context', 'ignoreWhitespace', 'syntax'];

/// How long a blame loads before the page says so, in ms.
const BLAME_SLOW = 1000;

/// A remark, as far as a move to it needs: the version it was written on,
/// and its place.
export type Remark = Pick<Comment, 'commit'> & {
  anchor?: Pick<Anchor, 'file' | 'side'> | null;
};

function touchesTheDiff(patch: object): boolean {
  const diff = (patch as { diff?: Record<string, unknown> }).diff;

  return diff !== undefined && SERVER_SIDE.some((name) => name in diff);
}

/// A thread of Gerrit as a remark, so that every count and the dialog of
/// Fix read it as they read a remark of the reader. Its id is `gerrit:<id>`.
export function asRemark(thread: GerritThread): Comment {
  const root = thread.comments.find((c) => c.id === thread.id) ?? thread.comments[0];
  return {
    id: `${GERRIT_PARENT}${thread.id}`,
    patchSet: thread.patchSet,
    commit: thread.commit,
    createdAt: root?.updated ?? '',
    updatedAt: root?.updated ?? '',
    scope: thread.line === null ? 'file' : 'line',
    body: root?.body ?? '',
    anchor: {
      file: thread.file,
      side: thread.side,
      startLine: thread.line,
      endLine: thread.line,
      startChar: null,
      endChar: null,
      blob: null,
      lineHash: null,
      context: [],
    },
    author: 'reader',
    parent: null,
    done: false,
    blocked: false,
    gerrit: null,
  };
}

export const useReview = defineStore('review', () => {
  const version = ref('');
  /// What Gerrit already holds for the change being read. Read only, and
  /// best effort: a server that says nothing leaves the list empty.
  const posted = ref<Posted>({ comments: [], placed: [] });
  /// The release and the commit under it, for the tooltip on the version.
  const build = ref('');
  const series = ref<Series | null>(null);
  const changeKey = ref<string | null>(null);
  const files = ref<FileEntry[]>([]);
  const filePath = ref<string | null>(null);
  const diff = ref<FileDiff | null>(null);
  const error = ref<string | null>(null);
  const busy = ref(false);
  // What is being read right now. The interface waits on a repository that
  // can be slow, and a reader who sees nothing move thinks it is stuck.
  const filesLoading = ref(0);
  const diffLoading = ref(0);
  /// An answer that arrives after the reader has moved on belongs to
  /// nothing. Every read checks that what it was asked for is still what is
  /// being read, rather than counting the reads: opening a change opens a
  /// file too, and a counter cannot tell those two apart.
  const review = ref<Review | null>(null);
  const patchSets = ref<PatchSet[]>([]);
  /// The read of the patch sets of the change being read, which opening the
  /// change does not wait for. A move that needs them waits for this.
  let patchSetsRead: Promise<unknown> = Promise.resolve();
  const gerrit = ref<GerritChange | null>(null);
  /// The patch set being read. The last one when it is not set.
  const patchSet = ref<number | undefined>(undefined);
  /// What that patch set is read against: `parent<n>` of a merge, or
  /// `ps:<n>` for an older version. Absent is the default base, which is
  /// the first parent of a change and the auto-merge of a merge.
  const against = ref<string | undefined>(undefined);
  /// The view the reader last chose. The configuration decides the first
  /// time, and the choice sticks after that.
  /// Everything the panel owns. It comes from the three layers on disk, so
  /// the next run starts the same way and the command line agrees.
  const config = ref<Config | null>(null);
  const split = computed(() => config.value?.ui.diff === 'side-by-side');
  /// The change page of Gerrit, rather than the series pane and one diff.
  const gerritLike = computed(() => config.value?.ui.layout === 'gerrit-like');
  /// In the Gerrit-like layout, the page of one file rather than the
  /// change page, as Gerrit has its diff page.
  const fileView = ref(false);
  const wrap = computed(() => config.value?.diff.wrap ?? false);
  const ignoreWs = computed(() => config.value?.diff.ignoreWhitespace ?? 'none');
  const mergeList = ref<MergeListItem[]>([]);

  /// True while the reader is on the merge under the boundary.
  /// Whether a newer qreview is out. Empty until the answer lands, and
  /// empty for ever when nothing answers.
  const release = ref<Release | null>(null);

  /// Every comment of the session, change by change, in reading order.
  const written = ref<ChangeComments[]>([]);

  /// Where the reader is, as the URL carries it. The browser keeps the
  /// history of these, so back and forward walk the review.
  const place = computed<Place | null>(() =>
    changeKey.value === null
      ? null
      : {
          change: changeKey.value,
          file: filePath.value ?? undefined,
          ps: patchSet.value,
          base: against.value,
          view: fileView.value && filePath.value !== null ? ('file' as const) : undefined,
        },
  );

  /// True when the change being read is a merge. Its bases are in the base
  /// selector, and the strip above the diff says what the auto-merge shows.
  const onMerge = computed(() =>
    (series.value?.changes ?? []).some(
      (change) => change.key === changeKey.value && change.isMerge,
    ),
  );
  /// How many comments the session holds, and how many each change holds.
  ///
  /// Only the remarks of the version under review are counted, because only
  /// those are exported. A round before this one left remarks the reader has
  /// dealt with, and counting them says there is work where there is none.
  /// The threads of Gerrit of every change, when REST answers. Read after
  /// the page, as the status of Gerrit is, and again after a refresh.
  const gerritThreads = ref<ChangeThreads[]>([]);
  /// True while the threads of Gerrit are read: on a slow link, the list
  /// of what is left to handle says that more may come.
  const gerritReading = ref(false);
  async function readGerritThreads() {
    gerritReading.value = true;
    try {
      gerritThreads.value = await api.gerritThreads();
    } catch {
      gerritThreads.value = [];
    } finally {
      gerritReading.value = false;
    }
  }

  /// The threads of Gerrit that wait for an answer, change by change, as
  /// remarks: they are work, as a remark of the reader is. A reply written
  /// here that resolves one makes it done. See section 6.8 of the design.
  const openGerrit = computed(() => {
    const out = new Map<string, Comment[]>();
    for (const change of gerritThreads.value) {
      const local = written.value.find((c) => c.key === change.key)?.comments ?? [];
      const answers = repliesBy(local);
      out.set(
        change.key,
        change.threads
          .filter(
            (t) =>
              t.waits &&
              !resolvesHere(answers.get(`${GERRIT_PARENT}${t.id}`) ?? [], (reply) =>
                sentState(change.key, reply),
              ),
          )
          .map(asRemark),
      );
    }
    return out;
  });

  /// Where a remark sent to Gerrit is now: still a draft, published in a
  /// thread, or deleted there. Null when it was not sent, or when Gerrit
  /// says nothing of the change.
  function sentState(key: string, comment: Comment): SentState | null {
    const id = comment.gerrit?.state === 'sent' ? comment.gerrit.id : null;
    const change = gerritThreads.value.find((c) => c.key === key);
    if (!id || !change) {
      return null;
    }
    if (change.threads.some((t) => t.comments.some((c) => c.id === id))) {
      return 'published';
    }
    if (change.drafts !== null && !change.drafts.includes(id)) {
      return 'deleted';
    }
    return 'draft';
  }

  /// The open threads of a change: the remarks here, and those of Gerrit.
  function openOf(change: ChangeComments): Comment[] {
    return [...open(change), ...(openGerrit.value.get(change.key) ?? [])];
  }

  /// What the reader has still to handle in a change: the open threads,
  /// and the remarks staged for Gerrit that wait for Send.
  function listedOf(change: ChangeComments): Comment[] {
    return [...toHandle(change), ...(openGerrit.value.get(change.key) ?? [])];
  }

  /// Every change that holds a thread, here or on Gerrit. A change with
  /// threads on Gerrit alone has no file in the store.
  const withThreads = computed<ChangeComments[]>(() => [
    ...written.value,
    ...gerritThreads.value
      .filter((change) => !written.value.some((c) => c.key === change.key))
      .map((change) => ({
        key: change.key,
        subject: series.value?.changes.find((c) => c.key === change.key)?.subject ?? '',
        commit: '',
        comments: [],
        versions: [],
      })),
  ]);

  const total = computed(() =>
    withThreads.value.reduce((sum, change) => sum + openOf(change).length, 0),
  );
  /// How many comments to handle sit in each file of the change being
  /// read. Out of the same list as To handle.
  const inFile = computed(() => {
    const counts = new Map<string, number>();
    const here = withThreads.value.find((change) => change.key === changeKey.value);

    for (const comment of here ? listedOf(here) : []) {
      const file = comment.anchor?.file;
      if (file) {
        counts.set(file, (counts.get(file) ?? 0) + 1);
      }
    }
    return counts;
  });

  /// How many Gerrit threads sit in each file of the versions on the screen.
  const postedInFile = computed(() => threadsByFile(posted.value.comments));

  const countOf = computed(() => {
    const counts = new Map<string, number>();
    for (const change of withThreads.value) {
      counts.set(change.key, openOf(change).length);
    }
    return counts;
  });
  /// How many comments to handle each change carries, as To handle lists
  /// them. A remark staged for Gerrit counts here, and not in countOf: it
  /// waits for Send, and the agent has nothing to fix in it.
  const listedCount = computed(() => {
    const counts = new Map<string, number>();
    for (const change of withThreads.value) {
      counts.set(change.key, listedOf(change).length);
    }
    return counts;
  });

  /// The threads of reviewers that wait, change by change, in the order of
  /// the comment list: newest change first. They come first there, since
  /// a reviewer waits on them.
  const gerritWaiting = computed(() =>
    [...withThreads.value]
      .reverse()
      .map((change) => ({
        key: change.key,
        subject: change.subject,
        threads: openGerrit.value.get(change.key) ?? [],
      }))
      .filter((change) => change.threads.length > 0),
  );

  /// How many commits one click of the boundary card asks for.
  const batchSize = computed(() => config.value?.series.batchSize ?? 5);

  const loadingFiles = computed(() => filesLoading.value > 0);
  const loadingDiff = computed(() => diffLoading.value > 0);

  /// Count one call in, and out whatever happens.
  ///
  /// A counter, not a flag: two reads can overlap, and the older one must
  /// not say that the newer one is done.
  async function track<T>(count: Ref<number>, work: Promise<T>): Promise<T> {
    count.value += 1;
    try {
      return await work;
    } finally {
      count.value -= 1;
    }
  }

  async function guard(work: () => Promise<void>) {
    busy.value = true;
    error.value = null;
    try {
      await work();
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e);
    } finally {
      busy.value = false;
    }
  }

  /// The moves that replace the file list now. Not every guard: a fetch from
  /// Gerrit can take long, and it does not touch the list.
  let moving: Promise<unknown> = Promise.resolve();

  async function move(work: () => Promise<void>) {
    const done = guard(work);
    moving = Promise.allSettled([moving, done]);
    await done;
  }

  /// Read the session, then open where the reader asked to be.
  ///
  /// `at` comes from the URL. A change it names that the series does not
  /// hold is not a failure: an old link, or a commit further back than this
  /// batch. The newest change opens instead, which is where a run starts.
  async function load(at?: Place | null) {
    await guard(async () => {
      const body = await api.session();
      version.value = body.version;
      build.value = body.build;
      series.value = body.series;
      config.value = body.config;

      void readWritten();
      void readGerritStatus();
      void readGerritThreads();
      // After the page, never before it: a reader came to read a diff.
      void api
        .update()
        .then((found) => {
          release.value = found;
        })
        .catch(() => undefined);

      const wanted = at && body.series.changes.some((c) => c.key === at.change) ? at : null;
      const first = body.series.changes[0];

      if (wanted) {
        await openPlace(wanted);
      } else if (first) {
        await openChange(first.key);
      }
    });
  }

  /// Open a place: its change, its file, and the version it was read at.
  ///
  /// Each step is skipped when the reader is already there, so walking the
  /// history inside one change reads one diff and no file list.
  async function openPlace(at: Place) {
    const other = at.change !== changeKey.value;
    if (other) {
      await openChange(at.change, at.file);
    }

    // Parent 1 of a commit with one parent is the default base, which the
    // selector lists once. An address written before can still name it.
    const base = at.base === 'parent1' && !onMerge.value ? undefined : at.base;

    // The file is opened with its version. The version on the screen may
    // not hold it: one version can add or drop a file that another has.
    if (at.ps !== patchSet.value || base !== against.value) {
      await openPatchSet(at.ps, base, at.file);
    } else if (!other && at.file && at.file !== filePath.value) {
      await openFile(at.file);
    }

    // The Gerrit-like layout: the change page with no file open, or the
    // page of one file.
    if (gerritLike.value && !at.file && filePath.value !== null) {
      closeFile();
    }
    fileView.value = gerritLike.value && at.view === 'file' && filePath.value !== null;
  }

  /** Load the next batch. It only appends, so nothing already read moves. */
  async function loadMore(count?: number) {
    await guard(async () => {
      series.value = await api.extend(count ?? batchSize.value);
    });
  }

  /// Open a change: its files, its remarks, and the diff of one file.
  ///
  /// `prefer` names the file to open when the change has it. A refresh uses
  /// it to leave the reader on the file that was on the screen.
  async function openChange(key: string, prefer?: string) {
    await move(async () => {
      changeKey.value = key;
      // Another change opens on its change page, as on Gerrit.
      fileView.value = false;
      mergeList.value = [];
      patchSet.value = undefined;
      against.value = undefined;
      patchSets.value = [];
      gerrit.value = null;

      posted.value = { comments: [], placed: [] };

      // Cleared before the read, not after it. A file the reader opens
      // while the list is on its way is a choice, and the first file of the
      // change must not take it back when the list lands.
      diff.value = null;
      filePath.value = null;

      // The patch sets are asked for on their own. That call reaches Gerrit
      // over ssh, and the file list must not wait a second for it. The
      // remarks already on the server ride the same answer.
      patchSetsRead = api
        .patchSets(key)
        .then((versions) => {
          if (changeKey.value !== key) {
            return;
          }
          patchSets.value = versions.sets;
          gerrit.value = versions.gerrit;
        })
        .catch(() => undefined);
      void loadPosted(key, undefined);

      const [comments, list] = await track(
        filesLoading,
        Promise.all([api.comments(key), api.files(key, undefined, undefined, ignoreWs.value)]),
      );
      if (changeKey.value !== key) {
        return;
      }
      review.value = comments;
      files.value = list;

      // A file of this change that the reader already picked stays. One from
      // the change before it does not: it is not in this list, and leaving
      // the pane on it would leave the reader nowhere.
      const chosen = filePath.value;
      if (chosen !== null && list.some((file) => file.path === chosen)) {
        return;
      }

      // In the Gerrit-like layout no file opens by itself: the file table shows
      // the whole list, as Gerrit does, and the reader opens a row. A place
      // that names a file, such as a link or a jump to a comment, still
      // opens it.
      const wanted = prefer ? files.value.find((f) => f.path === prefer && readable(f)) : undefined;
      const first = wanted ?? (gerritLike.value ? undefined : files.value.find((f) => readable(f)));
      if (first) {
        await openFile(first.path);
      }
    });
  }

  /// Read the repository again, and leave the reader where they were.
  ///
  /// The series on the screen is the one git held when the page loaded. A
  /// commit amended, a commit added or a rebase leaves it stale, and nothing
  /// on the screen says so. This is the reader asking what git holds now.
  ///
  /// A change that is still in the series opens again, on the file that was
  /// open. One that is gone leaves the reader on the newest change, which is
  /// what a fresh page would have shown.
  async function refresh() {
    await guard(async () => {
      const body = await api.refresh();
      series.value = body.series;
      void readWritten();
      void readGerritStatus();
      void readGerritThreads();
      // The server asks Gerrit again after a refresh, so the page does too:
      // a commit pushed since then has a page now.
      askedGerrit = new Set();
      gerritPages.value = {};

      const was = filePath.value;
      const here =
        body.series.changes.find((change) => change.key === changeKey.value) ??
        body.series.changes[0];

      if (!here) {
        changeKey.value = null;
        files.value = [];
        filePath.value = null;
        diff.value = null;
        return;
      }
      await openChange(here.key, was ?? undefined);
    });
  }

  async function openFile(path: string) {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      filePath.value = path;
      const read = await track(
        diffLoading,
        api.diff(key, path, patchSet.value, against.value, ignoreWs.value),
      );
      if (changeKey.value === key && filePath.value === path) {
        diff.value = read;
      }
    });
  }

  /// Close the diff that is open. The file table then shows no diff.
  /// Open the page of one file, as Gerrit opens its diff page.
  async function openFilePage(path: string) {
    fileView.value = true;
    if (path !== filePath.value) {
      await openFile(path);
    }
  }

  function closeFile() {
    filePath.value = null;
    diff.value = null;
    fileView.value = false;
  }

  async function loadMergeList() {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      mergeList.value = await api.mergeList(key);
    });
  }

  /// Read another version of the change, against another one.
  ///
  /// `prefer` names the file to open when that version has it. The file on
  /// the screen stays otherwise.
  async function openPatchSet(number: number | undefined, base?: string, prefer?: string) {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    const was = filePath.value;
    const wanted = prefer ?? was;

    await move(async () => {
      patchSet.value = number;
      against.value = base;
      // Counted from the start: until the new list lands, the one on the
      // screen belongs to the version before.
      const readList = async () => {
        review.value = await api.comments(key, number, base);
        void loadPosted(key, number, base);
        return api.files(key, number, base, ignoreWs.value);
      };
      files.value = await track(filesLoading, readList());

      const stays = files.value.find((f) => f.path === wanted && readable(f));
      const first = stays ?? files.value.find((f) => readable(f));
      const read = first
        ? await track(diffLoading, api.diff(key, first.path, number, base, ignoreWs.value))
        : null;

      // The reader can open a file while this is in flight. That choice is
      // newer than this one, so it wins.
      if (filePath.value !== was) {
        return;
      }
      diff.value = read;
      filePath.value = first?.path ?? null;
    });
  }

  /// The review as Markdown, in the clipboard.
  ///
  /// The clipboard is refused outside a secure context in some browsers, and
  /// the text is worth more than the convenience, so the failure hands it
  /// back rather than swallowing it.
  async function copyExport(scope: 'change' | 'series'): Promise<string | null> {
    const key = scope === 'change' ? (changeKey.value ?? undefined) : undefined;
    let text = '';
    await guard(async () => {
      text = await api.exportText(key);
      await navigator.clipboard.writeText(text);
    });
    return error.value ? text : null;
  }

  /// Bring a patch set that lives on Gerrit into this clone.
  async function fetchPatchSet(number: number) {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      await api.fetchPatchSet(key, number);
      const versions = await api.patchSets(key);
      patchSets.value = versions.sets;
      gerrit.value = versions.gerrit;
    });
  }

  /// Mark a change read, or unread.
  async function markChange(key: string, reviewed: boolean) {
    await guard(async () => {
      const updated = await api.markChange(key, reviewed);
      const change = series.value?.changes.find((c) => c.key === key);
      if (change) {
        change.reviewed = updated.reviewed;
      }
    });
  }

  /// A run of lines the diff does not carry, for opening the context.
  ///
  /// A failure is said, never swallowed. This was the one call of the store
  /// that let its error fall on the floor, so a run the server refused left
  /// the reader with a button that seemed to do nothing.
  /// The file on the screen, rendered. Asked for by the reader, never ahead.
  /// Where a file that the browser draws is fetched, on either side of the
  /// diff: a figure of the rendered file, an image of the change, or an
  /// HTML page.
  function drawnUrl(path: string, side: Side = 'new'): string {
    return api.blobUrl(changeKey.value ?? '', path, patchSet.value, side, against.value);
  }

  async function loadRendered(): Promise<string> {
    const key = changeKey.value;
    const file = filePath.value;
    if (!key || !file) {
      return '';
    }
    return (await api.rendered(key, file, patchSet.value, against.value, ignoreWs.value)).html;
  }

  async function loadLines(from: number, to: number) {
    const key = changeKey.value;
    const file = filePath.value;
    if (!key || !file) {
      return [];
    }
    try {
      error.value = null;

      return await api.lines(key, file, from, to, patchSet.value);
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e);

      return [];
    }
  }

  /// Where a comment lands in the patch set being read.
  function movedTo(id: string): { id: string; commit: string } | undefined {
    return review.value?.moved?.[id];
  }

  function placement(id: string): Placed | undefined {
    return review.value?.placed.find((p) => p.id === id);
  }

  /// Read what Gerrit holds on the two versions on the screen, and never let
  /// it stop anything.
  async function loadPosted(key: string, ps: number | undefined, base?: string) {
    try {
      const found = await api.posted(key, ps, base);
      // A reader who picked other versions meanwhile made a newer choice.
      if (changeKey.value === key && patchSet.value === ps && against.value === base) {
        posted.value = found;
      }
    } catch {
      posted.value = { comments: [], placed: [] };
    }
  }

  function postedPlacement(id: string): Placed | undefined {
    return posted.value.placed.find((p) => p.id === id);
  }

  /// The remarks of Gerrit that open a thread. A reply stands in the card
  /// of its thread, not on a line of its own.
  const postedRoots = computed(() => posted.value.comments.filter((c) => c.thread === c.id));

  /// The replies of a thread of Gerrit, oldest first.
  function postedRepliesOf(thread: string): PostedComment[] {
    return posted.value.comments
      .filter((c) => c.thread === thread && c.id !== thread)
      .sort((a, b) => (a.updated ?? '').localeCompare(b.updated ?? ''));
  }

  /// The remarks Gerrit holds whose line this version no longer has.
  function postedStranded(): PostedComment[] {
    return postedRoots.value.filter((c) => postedPlacement(c.id)?.lost);
  }

  /// The comments whose line this version does not have any more. They are
  /// never dropped, and the diff stands them on the file they were written
  /// on rather than in a list of their own.
  function stranded(): Comment[] {
    return comments().filter((c) => placement(c.id)?.lost);
  }

  /// The commit of the version on the screen.
  ///
  /// The diff shows the remarks written on it and no others: a remark of
  /// another version speaks of code that is not there. The pane lists them
  /// all, under the version each one belongs to.
  const reading = computed(() => {
    const last = patchSets.value[patchSets.value.length - 1];
    const set =
      patchSet.value === undefined
        ? last
        : patchSets.value.find((one) => one.number === patchSet.value);

    return set?.commit ?? currentSha.value;
  });

  /// The sha the change carries now.
  ///
  /// One definition of current, everywhere: a remark written on this sha is
  /// a current remark, and any other is a previous one, whichever version
  /// the reader happens to be looking at.
  const currentSha = computed(
    () => series.value?.changes.find((one) => one.key === changeKey.value)?.commit ?? '',
  );

  /// The version on the screen and its base, as the agent needs them: its
  /// worktree is not the series, so "this commit" must come from here.
  const viewing = computed<View | null>(() => {
    const key = changeKey.value;
    const commit = reading.value;
    const change = series.value?.changes.find((one) => one.key === key);
    if (!key || !commit || !change) {
      return null;
    }
    const set = patchSets.value.find((one) => one.commit === commit);
    const by = against.value;
    let base: string | null;
    if (by?.startsWith('ps:')) {
      base = patchSets.value.find((one) => `ps:${one.number}` === by)?.commit ?? null;
    } else if (by?.startsWith('parent')) {
      base = change.parents[Number(by.slice('parent'.length)) - 1] ?? null;
    } else if (change.isMerge) {
      // The auto-merge is no commit.
      base = null;
    } else {
      base = set?.parent ?? change.parents[0] ?? null;
    }
    return { key, commit, base, patchSet: set?.number ?? null };
  });

  watch(viewing, (now, before) => {
    if (now && JSON.stringify(now) !== JSON.stringify(before)) {
      void api.putView(now);
    }
  });

  /// True while the reader is on a version that is not the newest.
  ///
  /// An older version is history. Reading it is the point of a second
  /// round; writing on it is not, so the remarks are read only there.
  const readingOlder = computed(() => {
    const last = patchSets.value[patchSets.value.length - 1]?.number;

    return patchSet.value !== undefined && last !== undefined && patchSet.value !== last;
  });

  /// The commit of an older version on the left, when the reader compares
  /// two versions. It is on the screen too.
  const readingLeft = computed(() => {
    const number = against.value?.startsWith('ps:') ? Number(against.value.slice(3)) : NaN;

    return patchSets.value.find((one) => one.number === number)?.commit;
  });

  /// The comments the diff shows. See `shows`.
  /// A remark published on Gerrit shows as the thread of Gerrit, in its
  /// place. It stays in the store: a comment is never lost.
  function comments(): Comment[] {
    const key = changeKey.value ?? '';
    return (review.value?.comments ?? []).filter(
      (c) => c.parent === null && shows(c) && sentState(key, c) !== 'published',
    );
  }

  /// The page of the change on screen on Gerrit, when REST answers for it.
  const gerritUrl = computed(
    () => gerritThreads.value.find((c) => c.key === changeKey.value)?.url ?? null,
  );

  /// The changes of the series whose current version Gerrit does not hold.
  /// A reply sent now speaks of code the reviewer cannot read yet.
  function unpushed(keys: string[]): string[] {
    return keys.filter((key) => gerritThreads.value.some((c) => c.key === key && !c.pushed));
  }

  /// True when the diff shows a remark: it was written on a version on the
  /// screen. See `reading`. A remark on a removed line of the left version
  /// speaks of its parent, which no column shows.
  function shows(remark: Remark): boolean {
    return (
      isCurrent(remark, reading.value) ||
      (remark.commit === readingLeft.value && remark.anchor?.side === 'new')
    );
  }

  /// Open the file of a remark, on a version that shows the remark.
  ///
  /// The versions on the screen may not show it, or may not touch its file:
  /// one version can add or drop a file that another has. The remark then
  /// opens on the version it was written on, against its parent. Answers
  /// whether the file of the remark is on the screen.
  async function openRemark(key: string, remark: Remark): Promise<boolean> {
    const file = remark.anchor?.file || undefined;
    // What the jump before said is no answer to this one.
    error.value = null;
    if (key !== changeKey.value) {
      await openChange(key, file);
      // The reader can open another change while this one loads.
      if (key !== changeKey.value) {
        return false;
      }
    } else if (filesLoading.value > 0) {
      // A double-click, or a click while the change opens: the list on the
      // screen can be the one of the change or the version before.
      await moving;
      if (key !== changeKey.value) {
        return false;
      }
    }
    const listed = (path: string) => files.value.some((f) => f.path === path);

    if (!shows(remark) || (file !== undefined && !listed(file))) {
      await patchSetsRead;
      // An earlier jump that waited here too has just switched the version.
      if (filesLoading.value > 0) {
        await moving;
      }
      if (key !== changeKey.value) {
        return false;
      }
      const sets = patchSets.value;
      const own = sets.find((set) => set.commit === remark.commit);
      const number = own === sets[sets.length - 1] ? undefined : own?.number;
      if (own && (number !== patchSet.value || against.value !== undefined)) {
        await openPatchSet(number, undefined, file);
      }
    }
    if (file !== undefined && file !== filePath.value && listed(file)) {
      await openFile(file);
    }
    // The setting can leave the file out of the list. The file then does not
    // open, and the reader learns why. A change opened since then has a list
    // of its own.
    const hidden = file !== undefined && ignoreWs.value !== 'none' && !listed(file);
    if (hidden && key === changeKey.value && !error.value) {
      error.value = `${file} is not in the list of files. "Ignore whitespace" in the preferences hides a file that changes only whitespace.`;
    }
    return file !== undefined && filePath.value === file;
  }

  async function reload() {
    const key = changeKey.value;
    if (key) {
      review.value = await api.comments(key, patchSet.value, against.value);
    }
    await readWritten();
  }

  /// Read what the whole session holds. Every count on the screen comes
  /// from this one list, so no two of them can disagree.
  async function readWritten() {
    try {
      written.value = await api.allComments();
    } catch {
      // A count is not worth an error in the reader's face.
    }
  }

  async function addComment(comment: NewComment) {
    if (comment.ask) {
      askLeave();
      asking.value = true;
    }
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      await api.addComment(key, comment);
      await reload();
    });
  }

  async function editComment(id: string, edit: EditComment) {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      await api.editComment(key, id, edit);
      await reload();
    });
  }

  /// The replies of each remark of the change on the screen.
  const replies = computed(() => repliesBy(review.value?.comments ?? []));

  function repliesOf(id: string): Comment[] {
    return replies.value.get(id) ?? [];
  }

  async function reply(id: string, body: string, ask = false) {
    // The scope is the one of the thread; the server reads the parent.
    await addComment({ scope: 'line', parent: id, body, ask });
  }

  /// Reply to a thread of Gerrit. Staged, it goes out in the thread at the
  /// next Send, and `resolve` resolves it there.
  async function replyOnGerrit(
    thread: string,
    body: string,
    stage: { resolve: boolean } | null,
    ask = false,
  ) {
    await addComment({
      scope: 'line',
      parent: `${GERRIT_PARENT}${thread}`,
      body,
      ask,
      gerrit: stage ?? undefined,
    });
  }

  /// Ask the agent about a thread of Gerrit.
  async function askGerrit(thread: string) {
    askLeave();
    asking.value = true;
    const key = changeKey.value;
    if (key) {
      await guard(() => api.ask(key, `${GERRIT_PARENT}${thread}`));
    }
  }

  /// Apply a thread of Gerrit: the agent fixes what it asks, and stages a
  /// reply that resolves it. The fix of that thread alone.
  async function applyGerrit(thread: string) {
    askLeave();
    const key = changeKey.value;
    if (key) {
      await guard(() => api.fix(key, `${GERRIT_PARENT}${thread}`));
    }
  }

  /// The Done box of a thread of Gerrit: a staged reply `Done` that
  /// resolves it, as the Done button of Gerrit writes. Clearing the box
  /// takes back that reply while it is only staged. A reply that somebody
  /// wrote keeps its text, and stops resolving the thread.
  async function setGerritDone(thread: string, done: boolean) {
    if (done) {
      await replyOnGerrit(thread, 'Done', { resolve: true });
      return;
    }
    for (const reply of repliesOf(`${GERRIT_PARENT}${thread}`)) {
      if (reply.gerrit?.state !== 'staged' || !reply.gerrit.resolve) {
        continue;
      }
      if (reply.author === 'reader' && reply.body === 'Done') {
        await deleteComment(reply.id);
      } else {
        await editComment(reply.id, { gerrit: { resolve: false } });
      }
    }
  }

  async function askAgent(id: string) {
    askLeave();
    asking.value = true;
    const key = changeKey.value;
    const remark = review.value?.comments.find((c) => c.id === id);
    if (key && remark && awaitsAgent(remark, repliesOf(id))) {
      await guard(() => api.ask(key, id));
    }
  }

  async function setDone(id: string, done: boolean) {
    await editComment(id, { done });
  }

  /// Stage a remark for Gerrit, or keep it here.
  async function setGerrit(id: string, on: boolean) {
    await editComment(id, { gerrit: on ? {} : null });
  }

  /// True when Gerrit holds the version the change carries now, read
  /// against its parent. A remark goes to Gerrit on that patch set, and a
  /// local version has none. Gerrit knows no other left column.
  const onGerrit = computed(
    () =>
      against.value === undefined &&
      patchSets.value.some((set) => set.commit === currentSha.value && set.gerritRef !== undefined),
  );

  /// The open threads of the current version that wait for the reader,
  /// change by change.
  const blockedThreads = computed(() => {
    const out: { key: string; comment: Comment }[] = [];
    for (const change of written.value) {
      const answers = repliesBy(change.comments);
      for (const comment of open(change)) {
        if (isBlocked(answers.get(comment.id) ?? [])) {
          out.push({ key: change.key, comment });
        }
      }
    }
    return out;
  });
  const blockedChanges = computed(() => new Set(blockedThreads.value.map((t) => t.key)));
  const blockedFiles = computed(
    () =>
      new Set(
        blockedThreads.value
          .filter((t) => t.key === changeKey.value)
          .map((t) => t.comment.anchor?.file ?? ''),
      ),
  );

  /// Listen to the writes of the agent, and read again what they touch.
  ///
  /// The browser reloads after its own writes already, so only the
  /// agent's are acted on here. A failure waits a little and starts over:
  /// the review goes on without the agent.
  /// An agent listens, as the last answer of the events route said.
  const agent = ref(false);
  /// An agent listened, and stopped: the reader starts it again.
  const agentLeft = ref(false);
  /// What the agent does now.
  const task = ref<AgentTask | null>(null);
  /// The agent process that the server started, if any.
  const process = ref<ProcessState>('absent');

  /// The change on the screen, as every count reads it.
  const here = computed(() => written.value.find((change) => change.key === changeKey.value));
  /// The open threads of every change: what Fix the series hands over.
  const openSeries = computed(() =>
    withThreads.value.flatMap((change) =>
      openOf(change).map((comment) => ({ key: change.key, comment })),
    ),
  );
  /// The open threads of the change on the screen: what Fix this change
  /// hands over.
  const openHere = computed(() => openSeries.value.filter((t) => t.key === changeKey.value));
  /// Its done threads: what Clean deletes.
  const doneHere = computed(() =>
    here.value
      ? rounds(here.value).current.filter((comment) => comment.done && !comment.gerrit)
      : [],
  );
  const waitingHere = computed(() => blockedThreads.value.filter((t) => t.key === changeKey.value));

  /// The remarks staged for Gerrit, change by change: what Send sends. A
  /// staged remark stays on its patch set after an amend, so a previous
  /// one is sent too.
  const stagedSeries = computed(() =>
    written.value.flatMap((change) =>
      change.comments
        .filter(
          (comment) =>
            (comment.parent === null || comment.parent.startsWith(GERRIT_PARENT)) &&
            comment.gerrit?.state === 'staged',
        )
        // The dialog shows the text that goes out.
        .map((comment) => ({
          key: change.key,
          comment: { ...comment, body: lastWord(comment, change.comments) },
        })),
    ),
  );
  const stagedHere = computed(() => stagedSeries.value.filter((t) => t.key === changeKey.value));

  /// What the REST API of Gerrit allows this run. Asked once, and again
  /// after a refresh, which runs `gerrit.auth.command` again.
  const gerritStatus = ref<GerritStatus | null>(null);
  async function readGerritStatus() {
    try {
      gerritStatus.value = await api.gerritStatus();
    } catch {
      gerritStatus.value = null;
    }
  }

  /// Send the staged remarks to Gerrit as drafts. The remarks that Gerrit
  /// refused stay staged, and the answer names them.
  async function sendDrafts(scope: 'change' | 'series'): Promise<Sent | null> {
    const key = scope === 'change' ? (changeKey.value ?? undefined) : undefined;
    if (scope === 'change' && !key) {
      return null;
    }
    let out: Sent | null = null;
    await guard(async () => {
      out = await api.sendDrafts(key);
      // The new drafts first: a remark that turns sent before Gerrit's
      // list holds its id would show as deleted there.
      await readGerritThreads();
      await reload();
    });
    // A refused authorization changes what the run allows.
    await readGerritStatus();
    return out;
  }

  async function askFix(scope: 'change' | 'series') {
    askLeave();
    const key = changeKey.value;
    if (scope === 'series') {
      await guard(() => api.fix());
    } else if (key) {
      await guard(() => api.fix(key));
    }
  }

  async function clean() {
    const key = changeKey.value;
    if (key) {
      await guard(async () => {
        await api.clean(key);
        await reload();
      });
    }
  }

  let listening = false;
  /// The server stopped. Nothing on this page reaches it again: a new
  /// server has a new token, and most often a new port.
  const stopped = ref(false);
  /// The agent works on a fix. The page holds what the agent writes until
  /// it is done, then catches up once, rather than reloading at every step.
  const working = ref(false);
  /// Goes up each time a new version moved the unsaved remarks, so the diff
  /// opens their boxes on their new lines.
  const draftsMoved = ref(0);

  async function listen() {
    if (listening) {
      return;
    }
    listening = true;
    for (;;) {
      try {
        const start = await api.events();
        let after = start.next;
        let state = start.state;
        agent.value = start.agent;
        agentLeft.value = start.left;
        process.value = start.process;
        task.value = start.task;
        working.value = start.working;
        const held = new Catchup(
          {
            current: () => changeKey.value,
            followDrafts,
            refresh,
            reload,
            readWritten,
            told,
          },
          start.working,
        );
        for (;;) {
          const batch = await api.events(after, state);
          after = batch.next;
          state = batch.state;
          if (agent.value && !batch.agent) {
            tell('The agent disconnected', 'Ask it to run qreview wait again.');
          }
          agent.value = batch.agent;
          agentLeft.value = batch.left;
          process.value = batch.process;
          task.value = batch.task;
          working.value = batch.working;
          // An agent that left answers nothing: the hourglass would lie.
          asking.value &&= batch.agent;
          if (batch.reset) {
            await reload();
            // A new server knows nothing of what the reader reads.
            if (viewing.value) {
              void api.putView(viewing.value);
            }
            break;
          }
          await held.settle(batch.events, batch.working);
        }
      } catch (error) {
        if (serverGone(error) && (await stillGone())) {
          stopped.value = true;
          return;
        }
        await new Promise((resolve) => setTimeout(resolve, 5000));
      }
    }
  }

  /// Ask once more, a second later, before the page says the server is gone.
  async function stillGone(): Promise<boolean> {
    await new Promise((resolve) => setTimeout(resolve, 1000));
    try {
      await api.events();
      return false;
    } catch (error) {
      return serverGone(error);
    }
  }

  /// Tell a reader who looks elsewhere what the agent did.
  /// The reader asked the agent about a thread, and no answer came yet.
  const asking = ref(false);

  function told(what: 'fix' | 'answer') {
    asking.value = false;
    const waiting = blockedThreads.value.length;
    const questions = waiting
      ? `${waiting} ${waiting === 1 ? 'question waits' : 'questions wait'} for you.`
      : '';
    if (what === 'fix') {
      tell('The fix is done', questions || 'Its work is on the page.');
    } else {
      tell('The agent answered', questions || 'Its reply is on the thread.');
    }
  }

  /// Move the unsaved remarks of a version a migrate replaced.
  async function followDrafts(event: StoreEvent) {
    const { from, to, fromKey } = event;
    if (!from || !to || !fromKey) {
      return;
    }
    const moved = await moveDrafts(
      fromKey,
      event.key,
      async (places) => (await api.map(from, to, places)).places,
    ).catch(() => 0);
    if (moved > 0) {
      draftsMoved.value += 1;
    }
  }

  async function deleteComment(id: string) {
    const key = changeKey.value;
    if (!key) {
      return;
    }
    await guard(async () => {
      await api.deleteComment(key, id);
      await reload();
    });
  }

  /// Write what the panel changed, and read the file again as it landed.
  async function savePrefs(patch: object) {
    await move(async () => {
      config.value = await api.saveConfig(patch);

      // Only a setting the server reads is worth reading the diff again for.
      // Re-reading it for a colour or a view would replace what is on the
      // screen, and a comment box open on it would go with it.
      const key = changeKey.value;
      if (!key || !touchesTheDiff(patch)) {
        return;
      }
      const base = against.value;
      const was = filePath.value;
      files.value = await track(filesLoading, api.files(key, patchSet.value, base, ignoreWs.value));

      const stays = files.value.find((f) => f.path === was && readable(f));
      const first = stays ?? files.value.find((f) => readable(f));
      const read = first
        ? await track(diffLoading, api.diff(key, first.path, patchSet.value, base, ignoreWs.value))
        : null;

      // The reader can open another file while this is in flight, and that
      // choice is newer than this one.
      if (filePath.value !== was) {
        return;
      }
      filePath.value = first?.path ?? null;
      diff.value = read;
    });
  }

  /// The blame column is on. The browser keeps it, as it keeps the pane:
  /// it belongs to this screen, not to the tool.
  const blameShown = ref(localStorage.getItem('qreview.blame') === 'shown');
  /// Who wrote the lines on the left of the diff on the screen.
  const blame = ref<Blame | null>(null);

  /// True once the whole blame of the file on the screen has been on its way
  /// for `BLAME_SLOW` ms. Most files answer sooner, and a sign that shows
  /// for a moment only flickers.
  const blameBusy = ref(false);

  /// The blame by line, for the diff to paint. Null while the column is
  /// off. Empty while it loads, so the table keeps its shape.
  const blameLines = computed(() =>
    blameShown.value && diff.value && diff.value.path !== COMMIT_MSG
      ? byLine(blame.value ?? { commits: [] })
      : null,
  );

  /// The page on Gerrit of each commit of a blame that the server holds.
  const gerritPages = ref<Record<string, string>>({});
  /// The commits already asked about, whatever the answer.
  let askedGerrit = new Set<string>();

  /// Every new diff is a new left side: another file, version, base, or
  /// whitespace option. So the blame follows the diff, and nothing else.
  watch(diff, () => void loadBlame());

  /// Counts the loads, so that an answer to an earlier one is dropped.
  let blameLoads = 0;

  /// The lines of the series first, which take milliseconds, then the whole
  /// file, which can take seconds on a file with a long history.
  async function loadBlame() {
    const shown = diff.value;
    const key = changeKey.value;
    const load = ++blameLoads;
    blame.value = null;
    blameBusy.value = false;
    if (!blameShown.value || !shown || !key || shown.path === COMMIT_MSG) {
      return;
    }
    const ask = (part?: 'recent') =>
      api.blame(key, shown.path, patchSet.value, against.value, ignoreWs.value, part);
    const current = () => load === blameLoads;

    const slow = setTimeout(() => {
      if (current()) {
        blameBusy.value = true;
      }
    }, BLAME_SLOW);
    try {
      const recent = await ask('recent');
      if (current()) {
        blame.value = recent;
      }
      const whole = await ask();
      if (current()) {
        blame.value = whole;
      }
    } catch (e) {
      if (current()) {
        error.value = `The blame failed: ${e instanceof Error ? e.message : String(e)}`;
      }
    } finally {
      clearTimeout(slow);
      if (current()) {
        blameBusy.value = false;
      }
    }
  }

  function toggleBlame() {
    blameShown.value = !blameShown.value;
    localStorage.setItem('qreview.blame', blameShown.value ? 'shown' : 'hidden');
    void loadBlame();
  }

  /// Ask Gerrit about the commits of the blame on the screen that the series
  /// does not hold.
  ///
  /// Only the lines on the screen: a long file can carry thousands of
  /// commits, and each hundred is one more round trip to the server. A line
  /// becomes a link when its answer comes.
  async function findOnGerrit(shown: string[]) {
    const commits = shown.filter((c) => !askedGerrit.has(c) && !blameTarget(c));
    if (commits.length === 0) {
      return;
    }
    const asked = askedGerrit;
    commits.forEach((c) => asked.add(c));
    try {
      const { urls } = await api.gerritPages(commits);
      if (asked === askedGerrit) {
        gerritPages.value = { ...gerritPages.value, ...urls };
      }
    } catch {
      // Gerrit is optional. A line with no page is a line that goes nowhere.
      commits.forEach((c) => asked.delete(c));
    }
  }

  /// A commit of the series opens in the review, and a commit that Gerrit
  /// holds opens on Gerrit.
  function blameTarget(commit: string): BlameTarget | null {
    const change = series.value?.changes.find((c) => c.commit === commit);
    if (change) {
      return { key: change.key };
    }
    const url = gerritPages.value[commit];

    return url ? { url } : null;
  }

  function setSplit(value: boolean) {
    void savePrefs({ ui: { diff: value ? 'side-by-side' : 'unified' } });
  }

  return {
    review,
    comments,
    patchSets,
    gerrit,
    fetchPatchSet,
    copyExport,
    markChange,
    loadLines,
    loadRendered,
    drawnUrl,
    patchSet,
    against,
    openPatchSet,
    placement,
    movedTo,
    stranded,
    readingOlder,
    onGerrit,
    currentSha,
    reading,
    posted,
    postedPlacement,
    postedRoots,
    postedRepliesOf,
    postedStranded,
    addComment,
    editComment,
    deleteComment,
    repliesOf,
    reply,
    askAgent,
    setDone,
    setGerrit,
    stagedSeries,
    stagedHere,
    gerritThreads,
    sentState,
    gerritUrl,
    unpushed,
    replyOnGerrit,
    askGerrit,
    applyGerrit,
    setGerritDone,
    gerritStatus,
    readGerritStatus,
    sendDrafts,
    blockedThreads,
    blockedChanges,
    blockedFiles,
    listen,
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
    askFix,
    clean,
    config,
    savePrefs,
    split,
    setSplit,
    blameLines,
    blameBusy,
    toggleBlame,
    blameTarget,
    findOnGerrit,
    ignoreWs,
    wrap,
    version,
    build,
    series,
    changeKey,
    files,
    filePath,
    diff,
    error,
    busy,
    written,
    release,
    total,
    countOf,
    listedCount,
    openGerrit,
    gerritWaiting,
    gerritReading,
    batchSize,
    inFile,
    postedInFile,
    closeFile,
    openFilePage,
    gerritLike,
    fileView,
    place,
    loadingFiles,
    loadingDiff,
    mergeList,
    onMerge,
    load,
    openPlace,
    openRemark,
    loadMore,
    refresh,
    openChange,
    openFile,
    loadMergeList,
  };
});
