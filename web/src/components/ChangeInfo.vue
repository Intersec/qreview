<script setup lang="ts">
import { computed } from 'vue';
import type { ChangeSummary, GerritChange, PatchSet } from '@/api/types';
import { remarkCount, sshNote } from '@/remarks';

const props = defineProps<{
  /// The change on the server. Without one, the line of the classic layout
  /// shows nothing, and the box says what the clone knows.
  gerrit: GerritChange | null;
  sets: PatchSet[];
  /// The change being read, for what the clone knows of it.
  change?: ChangeSummary | null;
  /// The box of the change page of Gerrit, in the Gerrit-like layout,
  /// rather than a line above the patch set bar.
  boxed?: boolean;
}>();

/// The words Gerrit shows for a status.
const STATUS: Record<string, string> = {
  NEW: 'Active',
  MERGED: 'Merged',
  ABANDONED: 'Abandoned',
};

const status = computed(() => {
  const raw = props.gerrit?.status ?? '';
  return STATUS[raw] ?? raw;
});

/// The threads of the change, every version together, as Gerrit counts them.
const posted = computed(() => remarkCount(props.sets));
const ssh = computed(() => sshNote(props.sets));

/// Where those remarks are, so the reader knows which version to open.
const where = computed(() =>
  props.sets
    .filter((set) => (set.posted ?? 0) > 0)
    .map((set) => `Patchset ${set.number}`)
    .join(', '),
);
</script>

<template>
  <section v-if="gerrit || (boxed && change)" :class="boxed ? 'change-box' : 'change-line'">
    <p v-if="boxed" class="box-title">Change Info</p>
    <dl class="change-info">
      <template v-if="gerrit">
        <div>
          <dt>Change</dt>
          <dd>
            <a :href="gerrit.url" target="_blank" rel="noreferrer">{{ gerrit.number }}</a>
            <span class="status" :class="`status-${gerrit.status.toLowerCase()}`">{{
              status
            }}</span>
          </dd>
        </div>
        <div v-if="gerrit.owner">
          <dt>Owner</dt>
          <dd>{{ gerrit.owner }}</dd>
        </div>
        <div>
          <dt>Repo | Branch</dt>
          <dd>{{ gerrit.project }} | {{ gerrit.branch }}</dd>
        </div>
        <div v-if="gerrit.topic">
          <dt>Topic</dt>
          <dd>{{ gerrit.topic }}</dd>
        </div>
        <div>
          <dt>Comments</dt>
          <dd v-if="posted">
            {{ posted }} on Gerrit, on {{ where }}
            <span v-if="ssh" class="quiet ssh-note" :title="ssh">· over ssh</span>
          </dd>
          <dd v-else class="quiet">none on Gerrit</dd>
        </div>
      </template>
      <template v-else-if="change">
        <div>
          <dt>Author</dt>
          <dd>{{ change.author }}</dd>
        </div>
        <div>
          <dt>Gerrit</dt>
          <dd class="quiet">not on the server</dd>
        </div>
      </template>
      <div v-if="boxed && change && !change.worktree">
        <dt>Commit</dt>
        <dd>
          <code>{{ change.commit.slice(0, 12) }}</code>
        </dd>
      </div>
    </dl>
  </section>
</template>
