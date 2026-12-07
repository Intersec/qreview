<script setup lang="ts">
// The left pane of the Gerrit-like layout: the files of the change, then the
// comments to handle in the whole series, as the series pane has them.

import { ref } from 'vue';
import FileList from '../FileList.vue';
import PaneComments from '../PaneComments.vue';
import type { ChangeComments, Comment, FileEntry } from '@/api/types';

defineProps<{
  files: FileEntry[];
  filePath: string | null;
  /// The change being read.
  selected: string | null;
  /// True while the file list of the change is being read.
  loadingFiles: boolean;
  /// How many comments sit in each file of the change.
  inFile: Map<string, number>;
  /// How many Gerrit remarks sit in each file of the versions on the screen.
  postedInFile?: Map<string, number>;
  /// Every comment of the session, change by change.
  written: ChangeComments[];
  /// The threads of reviewers that wait, change by change.
  gerritWaiting: { key: string; subject: string; threads: Comment[] }[];
  /// True while the threads of Gerrit are read.
  gerritReading: boolean;
}>();
const emit = defineEmits<{
  openFile: [path: string];
  go: [key: string, remark: Comment];
}>();

const list = ref<InstanceType<typeof FileList> | null>(null);

defineExpose({ focusFilter: () => list.value?.focusFilter() });
</script>

<template>
  <nav class="side">
    <p class="pane-title side-head">Files · {{ files.length }}</p>
    <div class="side-scroll">
      <FileList
        ref="list"
        :files="files"
        :file-path="filePath"
        :loading="loadingFiles"
        :in-file="inFile"
        :posted-in-file="postedInFile"
        @open-file="emit('openFile', $event)"
      />
    </div>
    <PaneComments
      :written="written"
      :gerrit-waiting="gerritWaiting"
      :gerrit-reading="gerritReading"
      :open-key="selected"
      @go="(key, remark) => emit('go', key, remark)"
    />
  </nav>
</template>
