<script setup lang="ts">
// Send the remarks staged for Gerrit, of the change on the screen or of the
// whole series. Each one becomes a draft, which the reader publishes in
// Gerrit. See section 5.8 of the design.
//
// A dialog, as for Fix: the list says exactly what leaves this tool, and
// nothing leaves without Enter. It says which way the drafts go: over REST,
// or through the agent when the run has no credentials (section 6.10).

import { computed, onBeforeUnmount, onMounted } from 'vue';
import type { Comment, GerritStatus } from '@/api/types';
import { sendPath } from '@/send';

type Remark = { key: string; comment: Comment };

const props = defineProps<{
  /// The whole series, rather than the change on the screen.
  series: boolean;
  /// The remarks staged for Gerrit.
  staged: Remark[];
  /// What the REST API of Gerrit allows this run.
  status: GerritStatus | null;
  /// The remarks that Gerrit refused at the last send, by id.
  failed: Map<string, string>;
  /// True while the send runs.
  sending: boolean;
  /// The subject of a change, which heads its remarks in the series.
  subjectOf: (key: string) => string | undefined;
  /// The changes whose current version Gerrit does not hold yet.
  unpushed?: string[];
  /// An agent listens.
  agent?: boolean;
  /// The remarks handed to the agent that it has not reported yet.
  handed?: Set<string>;
  /// The remarks are those the agent holds: Send hands them again.
  again?: boolean;
  /// How many remarks of the scope the agent holds, left out of `staged`.
  held?: number;
}>();
const emit = defineEmits<{ send: []; close: [] }>();

const what = computed(() => (props.series ? 'the series' : 'this change'));
const path = computed(() => sendPath(props.status, props.agent ?? false));
const allowed = computed(() => path.value !== 'none');
const heldTitle = computed(() => (props.agent ? 'The agent is sending' : 'Held by the agent'));

function place(comment: Comment): string {
  const anchor = comment.anchor;
  if (!anchor) {
    return 'the change';
  }
  return anchor.startLine === null ? anchor.file : `${anchor.file}:${anchor.startLine}`;
}

function firstLine(comment: Comment): string {
  return comment.body.split('\n', 1)[0] ?? '';
}

/// The remarks change by change, in the order of the series.
const groups = computed(() => {
  const out: { key: string; subject: string; remarks: Remark[] }[] = [];
  for (const remark of props.staged) {
    const last = out[out.length - 1];
    if (last?.key === remark.key) {
      last.remarks.push(remark);
    } else {
      out.push({
        key: remark.key,
        subject: props.subjectOf(remark.key) ?? remark.key,
        remarks: [remark],
      });
    }
  }
  return out;
});

function confirm() {
  if (allowed.value && props.staged.length > 0 && !props.sending) {
    emit('send');
  }
}

/// The dialog owns the keyboard while it stands.
function onKey(event: KeyboardEvent) {
  if (event.key === 'Enter') {
    event.preventDefault();
    confirm();
  } else if (event.key === 'Escape') {
    emit('close');
  }
  event.stopImmediatePropagation();
}

onMounted(() => window.addEventListener('keydown', onKey, true));
onBeforeUnmount(() => window.removeEventListener('keydown', onKey, true));
</script>

<template>
  <div class="veil" @click.self="emit('close')">
    <div
      class="panel fix-panel"
      role="dialog"
      aria-modal="true"
      :aria-label="again ? heldTitle : `Send ${what} to Gerrit`"
    >
      <template v-if="staged.length === 0">
        <h2 class="panel-title">Nothing to send</h2>
        <p v-if="held" class="fix-note">
          The agent holds the {{ held === 1 ? 'remark' : `${held} remarks` }} of {{ what }} for
          Gerrit.
        </p>
        <p v-else class="fix-note">
          {{ series ? 'The series has' : 'This change has' }} no remark for Gerrit.
        </p>
        <p class="fix-keys clean-keys">
          <button type="button" class="action" @click="emit('close')">Close</button>
          <span class="clean-hint"><kbd>Esc</kbd> closes</span>
        </p>
      </template>
      <template v-else>
        <template v-if="again">
          <h2 class="panel-title">{{ heldTitle }}</h2>
          <p v-if="!agent" class="fix-note">
            The agent left before it reported {{ staged.length }}
            {{ staged.length === 1 ? 'remark' : 'remarks' }}. They stay staged: send them again when
            an agent listens.
          </p>
          <p v-else class="fix-note">
            The agent holds {{ staged.length }} {{ staged.length === 1 ? 'remark' : 'remarks' }} and
            creates the drafts on Gerrit. Each one shows as sent when the agent reports it. Send
            again only if the agent missed them: it may create a second draft of each.
          </p>
        </template>
        <template v-else>
          <h2 class="panel-title">Send {{ what }} to Gerrit</h2>
          <p class="fix-note">
            {{ staged.length }}
            {{ staged.length === 1 ? 'remark becomes a draft' : 'remarks become drafts' }}
            on Gerrit. Only you see a draft until you publish it there.
          </p>
          <p v-if="path === 'agent'" class="fix-note send-path">
            qreview has no credentials for Gerrit, so the agent creates the drafts with its own
            Gerrit tools. Each remark shows as sent when the agent reports it.
          </p>
        </template>
        <p v-if="path === 'rest'" class="fix-note send-path">
          Sent over the REST API of Gerrit, under your account.
        </p>
        <ul class="fix-list">
          <template v-for="group in groups" :key="group.key">
            <li v-if="series" class="fix-change">{{ group.subject }}</li>
            <li v-for="remark in group.remarks" :key="remark.comment.id">
              <code>{{ place(remark.comment) }}</code>
              <span v-if="remark.comment.parent" class="send-set">reply</span>
              <span class="send-set">patch set {{ remark.comment.gerrit?.patchSet }}</span>
              <span
                v-if="handed?.has(remark.comment.id)"
                class="send-set"
                title="Handed to the agent, which has not reported it yet"
                >with the agent</span
              >
              {{ firstLine(remark.comment) }}
              <p v-if="failed.has(remark.comment.id)" class="send-failed" role="alert">
                {{ failed.get(remark.comment.id) }}
              </p>
            </li>
          </template>
        </ul>
        <p v-if="allowed && unpushed?.length" class="send-failed" role="alert">
          Gerrit does not hold the newest version of
          {{
            unpushed.length === 1
              ? (subjectOf(unpushed[0]!) ?? 'this change')
              : `${unpushed.length} changes`
          }}. Push first, so the reviewers read your replies with the code they speak of.
        </p>
        <p v-if="!allowed" class="send-failed" role="alert">
          {{ status?.reason ?? 'Gerrit takes no draft from this run.' }}
        </p>
        <p v-if="sending" class="fix-keys">Sending…</p>
        <!-- Buttons as well as keys: a phone has no Enter to press. -->
        <p v-else-if="allowed" class="fix-keys clean-keys">
          <button type="button" class="action" @click="confirm">
            {{ again ? 'Send again' : unpushed?.length ? 'Send anyway' : 'Send' }}
          </button>
          <button type="button" class="action" @click="emit('close')">Cancel</button>
          <span class="clean-hint">
            <kbd>Enter</kbd>
            {{ again ? 'sends again' : unpushed?.length ? 'sends anyway' : 'sends' }} ·
            <kbd>Esc</kbd> closes
          </span>
        </p>
        <p v-else class="fix-keys clean-keys">
          <button type="button" class="action" @click="emit('close')">Close</button>
          <span class="clean-hint"><kbd>Esc</kbd> closes</span>
        </p>
      </template>
    </div>
  </div>
</template>
