<script setup lang="ts">
// The head of the page of one file, laid out as the diff page of Gerrit:
// the change and the file on the left, where the file stands and the way
// back up on the right.

import { computed } from 'vue';
import { COMMIT_MSG, label, readable as canRead } from '@/diff/paths';
import type { ChangeSummary, FileEntry, GerritChange } from '@/api/types';

const props = defineProps<{
  change: ChangeSummary | null;
  /// The change on the server. Its number links there, as on Gerrit.
  gerrit: GerritChange | null;
  files: FileEntry[];
  filePath: string | null;
}>();
const emit = defineEmits<{
  open: [path: string];
  step: [by: number];
  up: [];
}>();

/// Where the file stands among every file, a binary one included.
const place = computed(() => props.files.findIndex((f) => f.path === props.filePath));

/// The files that Prev and Next walk: a binary file that is not an image
/// has nothing to read.
const readable = computed(() => props.files.filter(canRead));
const at = computed(() => readable.value.findIndex((f) => f.path === props.filePath));

function name(file: FileEntry): string {
  return file.path === COMMIT_MSG ? 'Commit message' : label(file.path);
}
</script>

<template>
  <div class="file-head-bar">
    <a
      v-if="gerrit"
      class="change-number"
      :href="gerrit.url"
      target="_blank"
      rel="noreferrer"
      :title="`Change ${gerrit.number} on Gerrit`"
      >{{ gerrit.number }}</a
    >
    <span class="subject">{{ change?.subject }}</span>
    <select
      class="picker file-pick"
      aria-label="File"
      :value="filePath ?? ''"
      @change="emit('open', ($event.target as HTMLSelectElement).value)"
    >
      <option v-for="file in files" :key="file.path" :value="file.path" :disabled="!canRead(file)">
        {{ name(file) }}
      </option>
    </select>

    <span class="bar-actions">
      <span v-if="place >= 0" class="quiet">File {{ place + 1 }} of {{ files.length }}</span>
      <button
        type="button"
        class="link-button"
        :disabled="at <= 0"
        title="The file before ( [ )"
        @click="emit('step', -1)"
      >
        Prev
      </button>
      <button type="button" class="link-button" title="The change ( u )" @click="emit('up')">
        Up
      </button>
      <button
        type="button"
        class="link-button"
        :disabled="at < 0 || at >= readable.length - 1"
        title="The next file ( ] )"
        @click="emit('step', 1)"
      >
        Next
      </button>
    </span>
  </div>
</template>
