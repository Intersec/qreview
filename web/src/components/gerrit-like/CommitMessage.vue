<script setup lang="ts">
// The message of the version being read, in the middle of the change page
// as Gerrit shows it: a box as wide as the message, not as the page.

import { ref, watch } from 'vue';
import { api } from '@/api/client';
import type { ChangeSummary } from '@/api/types';

const props = defineProps<{
  changeKey: string | null;
  /// The patch set being read. Absent is the newest.
  patchSet: number | undefined;
  /// The change being read. The work that is not committed has no message.
  change: ChangeSummary | null;
}>();

/// A message longer than this is cut: the box is a summary, the file is
/// the whole of it.
const LINES = 200;

const text = ref('');
/// The message goes on past what the box shows.
const cut = ref(false);
/// Why the message could not be read, when it could not.
const failed = ref<string | null>(null);

watch(
  () => [props.changeKey, props.patchSet, props.change?.worktree] as const,
  async ([key, ps, worktree]) => {
    text.value = '';
    cut.value = false;
    failed.value = null;
    if (!key || worktree) {
      return;
    }
    try {
      // One line more than the box holds says whether the message goes on.
      const rows = await api.lines(key, '/COMMIT_MSG', 1, LINES + 1, ps);
      // A newer choice of the reader wins over this answer.
      if (key === props.changeKey && ps === props.patchSet) {
        cut.value = rows.length > LINES;
        text.value = rows
          .slice(0, LINES)
          .map((row) => row.text)
          .join('\n');
      }
    } catch (error) {
      if (key === props.changeKey && ps === props.patchSet) {
        failed.value = error instanceof Error ? error.message : String(error);
      }
    }
  },
  { immediate: true },
);
</script>

<template>
  <section class="commit-message">
    <p v-if="change?.worktree" class="quiet">The work that is not committed has no message yet.</p>
    <p v-else-if="failed" class="quiet" role="alert">The message could not be read: {{ failed }}</p>
    <template v-else>
      <pre>{{ text }}</pre>
      <p v-if="cut" class="quiet">
        The message goes on past {{ LINES }} lines. Open Commit message to read all of it.
      </p>
    </template>
  </section>
</template>
