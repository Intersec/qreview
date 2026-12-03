<script setup lang="ts">
import { computed } from 'vue';
import { COMMIT_MSG, readable as canRead } from '@/diff/paths';
import type { ChangeSummary, FileEntry, GerritChange } from '@/api/types';

const props = defineProps<{
  change: ChangeSummary | null;
  files: FileEntry[];
  filePath: string | null;
  /// The change on the server, when the remote names one.
  gerrit: GerritChange | null;
}>();
const emit = defineEmits<{ step: [by: number] }>();

const readable = computed(() => props.files.filter(canRead));
const at = computed(() => readable.value.findIndex((f) => f.path === props.filePath));
/// The place among every file, a binary one included, as Gerrit counts.
const place = computed(() => props.files.findIndex((f) => f.path === props.filePath));

// The diff on the screen, so the counts follow the base and the whitespace
// option. The message is not part of the work.
const lines = computed(() => {
  const work = readable.value.filter((f) => f.path !== COMMIT_MSG);
  return {
    added: work.reduce((sum, f) => sum + f.added, 0),
    removed: work.reduce((sum, f) => sum + f.removed, 0),
  };
});
</script>

<template>
  <div v-if="change" class="change-bar">
    <span class="subject">{{ change.subject }}</span>
    <span class="author">{{ change.author }}</span>
    <!-- The work that is not committed has a synthetic sha and no
       Change-Id. Printing either would invite a look-up that fails. -->
    <span v-if="change.worktree" class="tag tag-worktree">not committed</span>
    <code v-else class="quiet">{{ change.commit.slice(0, 12) }}</code>
    <a
      v-if="change.changeId && gerrit"
      class="change-id"
      :href="gerrit.url"
      target="_blank"
      rel="noreferrer"
      :title="`Change ${gerrit.number} on Gerrit`"
      >{{ change.changeId }}</a
    >
    <code v-else-if="change.changeId" class="quiet change-id">{{ change.changeId }}</code>
    <span v-else-if="!change.worktree" class="tag">no Change-Id</span>
    <span v-if="files.length > 0" class="stat">
      <span class="added">+{{ lines.added }}</span
      ><span class="removed">−{{ lines.removed }}</span>
    </span>

    <span class="bar-actions">
      <span v-if="place >= 0" class="quiet">File {{ place + 1 }} of {{ files.length }}</span>
      <button
        type="button"
        class="chip"
        :disabled="at <= 0"
        title="The file before ( k )"
        @click="emit('step', -1)"
      >
        Prev
      </button>
      <button
        type="button"
        class="chip"
        :disabled="at < 0 || at >= readable.length - 1"
        title="The next file ( j )"
        @click="emit('step', 1)"
      >
        Next
      </button>
    </span>
  </div>
</template>
