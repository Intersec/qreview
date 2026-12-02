<script setup lang="ts">
// The Comments tab of the change page, as Gerrit has it: every thread of
// the change, every patch set together, grouped by file. Unresolved shows
// those that wait, All shows the resolved ones too.

import { computed, ref, watch } from 'vue';
import { asRemark } from '@/stores/review';
import { COMMIT_MSG, label } from '@/diff/paths';
import type { Comment, GerritThread } from '@/api/types';

const props = defineProps<{
  /// The threads of Gerrit on the change. Only REST gives them.
  threads: GerritThread[];
  /// The remarks of the review on the change, the first of each thread.
  remarks: Comment[];
  /// REST answers, so the threads of Gerrit are known.
  rest: boolean;
  /// The change is on Gerrit.
  gerrit: boolean;
}>();
const emit = defineEmits<{ go: [remark: Comment] }>();

interface Row {
  key: string;
  file: string;
  line: number | null;
  author: string;
  body: string;
  patchSet: number;
  unresolved: boolean;
  /// `Gerrit` for a thread of the server, `qreview` for a remark here.
  from: 'Gerrit' | 'qreview';
  remark: Comment;
}

const rows = computed<Row[]>(() => [
  ...props.threads.map((thread) => {
    const first = thread.comments.find((c) => c.id === thread.id) ?? thread.comments[0];
    return {
      key: `g-${thread.id}`,
      file: thread.file,
      line: thread.line,
      author: first?.author ?? '',
      body: first?.body ?? '',
      patchSet: thread.patchSet,
      unresolved: thread.unresolved && !thread.done,
      from: 'Gerrit' as const,
      remark: asRemark(thread),
    };
  }),
  ...props.remarks.map((remark) => ({
    key: `q-${remark.id}`,
    file: remark.anchor?.file ?? COMMIT_MSG,
    line: remark.anchor?.startLine ?? null,
    author: remark.author === 'agent' ? (remark.agentName ?? 'agent') : 'you',
    body: remark.body,
    patchSet: remark.patchSet,
    unresolved: !remark.done,
    from: 'qreview' as const,
    remark,
  })),
]);

const unresolved = computed(() => rows.value.filter((row) => row.unresolved));

/// Unresolved when something waits, All otherwise, as Gerrit opens it.
const filter = ref<'unresolved' | 'all'>('unresolved');
watch(
  () => unresolved.value.length === 0,
  (none) => {
    filter.value = none ? 'all' : 'unresolved';
  },
  { immediate: true },
);

/// The rows shown, by file in the order of their paths, the message first.
const groups = computed(() => {
  const shown = filter.value === 'all' ? rows.value : unresolved.value;
  const byFile = new Map<string, Row[]>();
  for (const row of shown) {
    byFile.set(row.file, [...(byFile.get(row.file) ?? []), row]);
  }
  const order = (path: string) => (path === COMMIT_MSG ? '' : path);
  return [...byFile.entries()]
    .sort(([a], [b]) => order(a).localeCompare(order(b)))
    .map(([file, list]) => ({
      file,
      rows: list.sort((a, b) => (a.line ?? 0) - (b.line ?? 0)),
    }));
});

function fileName(path: string): string {
  return path === COMMIT_MSG ? 'Commit message' : label(path);
}

function firstLine(text: string): string {
  return text.split('\n', 1)[0];
}
</script>

<template>
  <div class="comments-tab">
    <div class="comments-filter" role="radiogroup" aria-label="Which threads">
      <label>
        <input v-model="filter" type="radio" value="unresolved" />
        Unresolved ({{ unresolved.length }})
      </label>
      <label>
        <input v-model="filter" type="radio" value="all" />
        All ({{ rows.length }})
      </label>
    </div>
    <p v-if="gerrit && !rest" class="quiet pad">
      The threads of Gerrit need REST: set gerrit.auth.command to list them here.
    </p>
    <p v-if="groups.length === 0" class="note">No comments yet.</p>
    <section v-for="group in groups" :key="group.file" class="comments-file">
      <h3>{{ fileName(group.file) }}</h3>
      <button
        v-for="row in group.rows"
        :key="row.key"
        type="button"
        class="row-button comment-row"
        :class="row.unresolved ? 'is-unresolved' : 'is-resolved'"
        @click="emit('go', row.remark)"
      >
        <span class="comment-line">{{ row.line === null ? 'File' : `Line ${row.line}` }}</span>
        <span class="comment-who">{{ row.author }}</span>
        <span class="comment-body">{{ firstLine(row.body) }}</span>
        <span class="talk-tag">{{ row.from }}</span>
        <span class="talk-tag">{{ row.unresolved ? 'Unresolved' : 'Resolved' }}</span>
        <span class="quiet">Patchset {{ row.patchSet }}</span>
      </button>
    </section>
  </div>
</template>
