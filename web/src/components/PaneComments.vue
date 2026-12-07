<script setup lang="ts">
// The foot of a left pane: the comments to handle, under a bar that makes
// the list taller or shorter. The series pane and the file pane share it.

import { ref } from 'vue';
import CommentList from './CommentList.vue';
import PaneSplit from './PaneSplit.vue';
import type { ChangeComments, Comment } from '@/api/types';

const props = defineProps<{
  written: ChangeComments[];
  /// The threads of reviewers that wait, change by change.
  gerritWaiting: { key: string; subject: string; threads: Comment[] }[];
  /// True while the threads of Gerrit are read.
  gerritReading: boolean;
  openKey: string | null;
}>();
const emit = defineEmits<{ go: [key: string, remark: Comment] }>();

/// How tall the list of comments is. Its title must stay on the screen,
/// and so must a line or two of the pane above it.
const LIST_MIN = 28;
const listHeight = ref(Number(localStorage.getItem('qreview.comments.height')) || 180);

function taller(by: number) {
  const room = Math.max(LIST_MIN, window.innerHeight - 200);
  listHeight.value = Math.min(Math.max(listHeight.value - by, LIST_MIN), room);
}

function keepHeight() {
  localStorage.setItem('qreview.comments.height', String(Math.round(listHeight.value)));
}
</script>

<template>
  <PaneSplit
    v-if="props.written.length > 0 || props.gerritWaiting.length > 0"
    direction="horizontal"
    label="Make the list of comments taller or shorter"
    @move="taller"
    @done="keepHeight"
  />
  <!-- Last, and it takes the room that is left rather than pushing the
       list above out of the pane. -->
  <CommentList
    :height="listHeight"
    :written="written"
    :gerrit="gerritWaiting"
    :gerrit-reading="gerritReading"
    :open-key="openKey"
    @go="(key, remark) => emit('go', key, remark)"
  />
</template>
