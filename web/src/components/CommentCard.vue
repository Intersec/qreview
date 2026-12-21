<script setup lang="ts">
import { computed, inject, ref, watch } from 'vue';
import CommentBox from './CommentBox.vue';
import { read, threadSlot } from '@/diff/drafts';
import { render } from '@/diff/markdown';
import { FOLD_DONE, THREADS, awaitsAgent, isBlocked } from '@/diff/threads';
import { isCurrent } from '@/diff/versions';
import type { Comment, PatchSet } from '@/api/types';

const props = defineProps<{
  comment: Comment;
  /// True on a version that is not the newest. An older version is history:
  /// it is read, and written on from the newest one.
  readOnly?: boolean;
  /// Set when the line this remark spoke of is not in this version. The card
  /// then stands at the top of its file rather than on a line, and says so.
  stranded?: boolean;
  /// The sha the change carries now. A remark written on any other one is a
  /// previous remark: it is counted nowhere and exported nowhere.
  at: string;
  /// The versions of the change, so a previous remark can name the patch set
  /// it belongs to as well as the sha. A sha alone is a needle in a reflog.
  sets?: PatchSet[];
}>();
const emit = defineEmits<{ edit: [id: string, body: string]; remove: [id: string] }>();

/// The comment of the thread being edited: the remark or one reply.
const editingId = ref<string | null>(null);
const editing = computed(() => editingId.value !== null);
const replying = ref(false);

/// Absent where no review provides it, as in a test of this card alone.
const threads = inject(THREADS, null);
const replies = computed(() => threads?.repliesOf(props.comment.id) ?? []);
/// The agent asked the reader, and waits for the answer.
const blocked = computed(() => isBlocked(replies.value));
const agent = computed(() => props.comment.author === 'agent');
const askable = computed(() => awaitsAgent(props.comment, replies.value));

/// A done thread is folded, and one click on its head unfolds it without
/// a change of state. A thread that waits for the reader is never folded.
///
/// `e` and `E` fold or unfold every done thread at once. A card that comes
/// later, on a line opened since, follows what the reader asked.
const foldDone = inject(FOLD_DONE, null);
const folded = ref(foldDone?.value?.folded ?? props.comment.done);
watch(
  () => props.comment.done,
  (done) => {
    folded.value = done;
  },
);
watch(
  () => foldDone?.value,
  (asked) => {
    if (asked) {
      folded.value = asked.folded;
    }
  },
);
const shut = computed(() => folded.value && props.comment.done && !blocked.value);

/// The first line of the remark, for the head of a folded thread.
const summary = computed(() => props.comment.body.split('\n', 1)[0] ?? '');

function author(comment: Comment): string {
  return comment.author === 'agent' ? 'Agent' : 'You';
}

async function sendReply(body: string, ask: boolean) {
  replying.value = false;
  await threads?.reply(props.comment.id, body, ask);
  asked.value = ask;
}

/// The thread was sent to the agent, and no answer has come back yet.
const asked = ref(false);
watch(
  () => replies.value.length,
  () => {
    if (replies.value[replies.value.length - 1]?.author === 'agent') {
      asked.value = false;
    }
  },
);

async function askAgent() {
  asked.value = true;
  await threads?.ask(props.comment.id);
}

async function toggleDone(event: Event) {
  await threads?.setDone(props.comment.id, (event.target as HTMLInputElement).checked);
}

/// A draft on Gerrit is changed there: here it is read only.
const sent = computed(() => props.comment.gerrit?.state === 'sent');
/// A sent remark whose draft was deleted on Gerrit left nothing there: it
/// can be staged again.
const gone = computed(() => sent.value && threads?.sentState?.(props.comment) === 'deleted');

/// The For Gerrit box: on a remark that is not sent yet, in a column that
/// Gerrit takes. A staged remark can always come back here.
const stageable = computed(
  () =>
    threads?.setGerrit !== undefined &&
    (!sent.value || gone.value) &&
    (props.comment.gerrit?.state === 'staged' ||
      (threads.gerritSides?.value ?? []).includes(props.comment.anchor?.side ?? 'new')),
);

/// The reply that a staged thread sends: its newest one. The reader often
/// asks the agent to word the remark, and the answer is what goes out.
const outgoing = computed(() =>
  props.comment.gerrit?.state === 'staged'
    ? replies.value[replies.value.length - 1]?.id
    : undefined,
);

async function toggleGerrit(event: Event) {
  await threads?.setGerrit?.(props.comment.id, (event.target as HTMLInputElement).checked);
}

function when(comment: Comment): string {
  return comment.createdAt.slice(0, 16).replace('T', ' ');
}

/// The place the remark was written on, which this version no longer has.
const place = computed(() => {
  const anchor = props.comment.anchor;
  if (!anchor) {
    return '';
  }
  return anchor.startLine === null ? anchor.file : `${anchor.file}:${anchor.startLine}`;
});

/// The version a previous remark was written on. A current remark says
/// nothing: it belongs to the code under it.
const version = computed(() =>
  isCurrent(props.comment, props.at) ? '' : props.comment.commit.slice(0, 8),
);

/// The thread this copy became, when it left this version by a migrate.
const moved = computed(() => threads?.movedTo?.(props.comment.id));
const movedSet = computed(
  () => props.sets?.find((set) => set.commit === moved.value?.commit)?.number,
);

/// The patch set that version was, when the change still has it in its list.
const patchSet = computed(
  () => props.sets?.find((set) => set.commit === props.comment.commit)?.number,
);

/// A remark that cannot be edited or deleted.
///
/// A previous remark belongs to a round that is over, and the version it
/// speaks of is not the one on the screen. It is a record of that round, and
/// a record that can be rewritten is not one. Reading an older patch set
/// freezes the current remarks too: the newest version is where a review is
/// written.
const frozen = computed(() => props.readOnly || version.value !== '');

/// The words above the last answer of the agent. That answer speaks of them
/// as they stood, so they must not change under it.
const answered = computed(() => {
  const thread = [props.comment, ...replies.value];
  const last = thread.map((c) => c.author).lastIndexOf('agent');
  return new Set(thread.slice(0, Math.max(last, 0)).map((c) => c.id));
});

// A box left with unsaved text opens again when the card comes back, so a
// reload under the reader's hands costs nothing.
if (!frozen.value) {
  editingId.value =
    [props.comment, ...replies.value].find(
      (c) => !answered.value.has(c.id) && read(threadSlot(c.id, 'edit')) !== '',
    )?.id ?? null;
  replying.value = read(threadSlot(props.comment.id, 'reply')) !== '';
}

/// A reply the reader wrote, on a thread still open to writing, that the
/// agent has not answered. The agent's words are its own.
function mine(answer: Comment): boolean {
  return !frozen.value && answer.author === 'reader' && !answered.value.has(answer.id);
}

function saveEdit(id: string, body: string) {
  emit('edit', id, body);
  editingId.value = null;
}
</script>

<template>
  <article
    class="talk-box"
    :class="[
      stranded ? 'talk-stranded' : '',
      version ? 'talk-previous' : '',
      agent ? 'talk-agent' : '',
      comment.done ? 'talk-done' : '',
      shut ? 'talk-folded' : '',
      blocked ? 'talk-blocked' : '',
    ]"
  >
    <p class="talk-head">
      <button
        v-if="comment.done && !blocked"
        type="button"
        class="talk-fold"
        :aria-expanded="!shut"
        :title="shut ? 'Show this done thread' : 'Fold this done thread'"
        @click="folded = !folded"
      >
        <span>{{ shut ? '▸' : '▾' }}</span>
        <span>{{ when(comment) }}</span>
        <span v-if="agent" class="talk-tag">agent</span>
        <span class="talk-tag">done</span>
        <span v-if="shut" class="talk-summary">{{ summary }}</span>
        <span v-if="shut && replies.length" class="talk-summary"
          >· {{ replies.length }} {{ replies.length === 1 ? 'reply' : 'replies' }}</span
        >
      </button>
      <template v-else>
        <span>{{ when(comment) }}</span>
        <span v-if="agent" class="talk-tag">agent</span>
        <span v-if="blocked" class="talk-tag talk-tag-waiting">waits for you</span>
        <span
          v-if="comment.gerrit?.state === 'staged'"
          class="talk-tag talk-tag-gerrit"
          :title="
            outgoing
              ? 'The newest reply of this thread goes to Gerrit when you click Send'
              : 'This remark goes to Gerrit when you click Send'
          "
          >for Gerrit</span
        >
        <span
          v-else-if="gone"
          class="talk-tag"
          title="This draft was deleted on Gerrit. Check For Gerrit to send it again"
          >deleted on Gerrit</span
        >
        <a
          v-else-if="sent && threads?.gerritUrl?.value"
          class="talk-tag talk-tag-gerrit"
          :href="threads.gerritUrl.value"
          target="_blank"
          rel="noopener"
          title="This remark is a draft on Gerrit. Edit or publish it there"
          >draft on Gerrit</a
        >
        <span
          v-else-if="sent"
          class="talk-tag talk-tag-gerrit"
          title="This remark is a draft on Gerrit. Edit or publish it there"
          >draft on Gerrit</span
        >
      </template>
      <button
        v-if="moved"
        type="button"
        class="talk-tag talk-moved"
        title="This thread moved on with the code. Open it on the newest version"
        @click="threads?.follow?.(moved.id)"
      >
        moved to {{ movedSet ? `patch set ${movedSet}` : moved.commit.slice(0, 8) }} →
      </button>
      <span v-else-if="version" class="talk-tag">previous</span>
      <span v-if="stranded" class="talk-tag">no line here</span>
      <code v-if="stranded" class="was-on">{{ place }}</code>
      <span class="spacer"></span>
      <span v-if="version && patchSet">patch set {{ patchSet }} · {{ version }}</span>
      <span v-else-if="version">{{ version }}</span>
    </p>

    <template v-if="!shut">
      <div class="talk-body">
        <CommentBox
          v-if="editingId === comment.id"
          :start="comment.body"
          :draft="threadSlot(comment.id, 'edit')"
          label="Edit the comment"
          @save="(body) => saveEdit(comment.id, body)"
          @cancel="editingId = null"
        />
        <!-- eslint-disable-next-line vue/no-v-html -- sanitized in diff/markdown.ts -->
        <div v-else class="prose-comment" v-html="render(comment.body)"></div>
      </div>

      <div
        v-for="answer in replies"
        :key="answer.id"
        class="talk-reply"
        :class="[
          answer.author === 'agent' ? 'talk-reply-agent' : '',
          answer.blocked && answer.author === 'agent' ? 'talk-reply-waiting' : '',
        ]"
      >
        <p class="talk-reply-head">
          <span class="talk-who">{{ author(answer) }}</span>
          <span>{{ when(answer) }}</span>
          <span v-if="answer.blocked && answer.author === 'agent'" class="talk-tag talk-tag-waiting"
            >question</span
          >
          <span
            v-if="answer.id === outgoing"
            class="talk-tag talk-tag-gerrit"
            title="This reply goes to Gerrit when you click Send"
            >for Gerrit</span
          >
          <template v-if="mine(answer) && !editing && !replying">
            <span class="spacer"></span>
            <button type="button" class="action" @click="editingId = answer.id">Edit</button>
            <button type="button" class="action" @click="emit('remove', answer.id)">Delete</button>
          </template>
          <!-- The text that goes to Gerrit, whoever wrote it: the reader reads
               it, and edits it if needed, before Send. -->
          <template v-else-if="answer.id === outgoing && !readOnly && !editing && !replying">
            <span class="spacer"></span>
            <button type="button" class="action" @click="editingId = answer.id">Edit</button>
          </template>
        </p>
        <CommentBox
          v-if="editingId === answer.id"
          :start="answer.body"
          :draft="threadSlot(answer.id, 'edit')"
          label="Edit the reply"
          @save="(body) => saveEdit(answer.id, body)"
          @cancel="editingId = null"
        />
        <!-- eslint-disable-next-line vue/no-v-html -- sanitized in diff/markdown.ts -->
        <div v-else class="prose-comment" v-html="render(answer.body)"></div>
      </div>

      <div v-if="replying" class="talk-body">
        <CommentBox
          label="Reply"
          :draft="threadSlot(comment.id, 'reply')"
          askable
          @save="sendReply"
          @cancel="replying = false"
        />
      </div>

      <div v-if="!editing && !replying && !frozen" class="talk-foot">
        <!-- A remark for Gerrit is a message to a colleague, and no work to be done. -->
        <label v-if="threads && !comment.gerrit" class="talk-done-box">
          <input type="checkbox" :checked="comment.done" @change="toggleDone" />
          Done
        </label>
        <label
          v-if="stageable"
          class="talk-done-box"
          title="Send this thread to Gerrit as a draft: its newest reply, or the remark when it has none"
        >
          <input
            type="checkbox"
            :checked="comment.gerrit?.state === 'staged'"
            @change="toggleGerrit"
          />
          For Gerrit
        </label>
        <span class="spacer"></span>
        <span v-if="asked || threads?.answering?.value === comment.id" class="talk-hint"
          >Asked</span
        >
        <button
          v-else-if="threads && !comment.done && askable"
          type="button"
          class="action"
          title="Ask the agent to answer this thread"
          @click="askAgent"
        >
          Ask agent
        </button>
        <button v-if="threads" type="button" class="action" @click="replying = true">Reply</button>
        <button
          v-if="!answered.has(comment.id) && !sent"
          type="button"
          class="action"
          @click="editingId = comment.id"
        >
          Edit
        </button>
        <!-- Deleting the remark deletes the whole thread, so no answer outlives its question. -->
        <button type="button" class="action" @click="emit('remove', comment.id)">Delete</button>
      </div>
    </template>
  </article>
</template>
