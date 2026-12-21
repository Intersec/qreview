<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from 'vue';
import type { GerritChange, PatchSet } from '@/api/types';
import { remarkCount } from '@/remarks';

const props = defineProps<{
  sets: PatchSet[];
  current: number | undefined;
  against: string | undefined;
  gerrit: GerritChange | null;
  /// The parents of the commit. Two or more mean a merge, and each one is
  /// a base the reader can pick, the way Gerrit offers them.
  parents: string[];
  /// Show the bar even for a change of one version, where it has nothing to
  /// pick but the hash to copy.
  always?: boolean;
}>();
const emit = defineEmits<{ open: [ps: number | undefined, base?: string]; fetch: [ps: number] }>();

const merge = computed(() => props.parents.length > 1);

/// What the default base reads as. On a merge it is the auto-merge, which
/// is the conflict resolution and nothing that was reviewed elsewhere. A
/// root commit has no parent: the server reads it against the empty tree.
const first = computed(() => {
  if (merge.value) {
    return 'Base | the auto-merge';
  }
  return props.parents.length === 0 ? 'Base | the empty tree' : 'Base | its parent';
});

const last = computed(() => props.sets[props.sets.length - 1]?.number);
const reading = computed(() => props.current ?? last.value);

const target = computed(() => props.sets.find((s) => s.number === reading.value));
const baseSet = computed(() => {
  const number = Number(props.against?.replace('ps:', ''));
  return Number.isFinite(number) ? props.sets.find((s) => s.number === number) : undefined;
});

/// Older follows Gerrit: the patch sets it knows go by their number. A
/// version that it never saw is older than the commit under review, and
/// newer than the patch sets before that commit. Neither the list, which
/// puts the commit under review last, nor the dates, where an amend keeps
/// the date of the author, can say it.
function older(a: PatchSet, b: PatchSet): boolean {
  if (a.gerritRef && b.gerritRef) {
    return a.number < b.number;
  }
  if (!a.gerritRef && !b.gerritRef) {
    return props.sets.indexOf(a) < props.sets.indexOf(b);
  }
  const reviewed = props.sets[props.sets.length - 1];
  const pushed = a.gerritRef ? a : b;
  const before = !reviewed.gerritRef || pushed.number < reviewed.number;
  return pushed === a ? before : !before;
}

/// A version is read only against an older one. A pair that an older address
/// names the other way stays listed, so the bar still says what is on the
/// screen.
const bases = computed(() =>
  props.sets.filter(
    (s) => target.value === undefined || older(s, target.value) || s === baseSet.value,
  ),
);
const targets = computed(() =>
  props.sets.filter(
    (s) => baseSet.value === undefined || older(baseSet.value, s) || s === target.value,
  ),
);

/// Two versions written on different parents. The diff paints apart the
/// lines that the rebase brought, and the bar says what its colours mean.
const rebased = computed(
  () => target.value && baseSet.value && target.value.parent !== baseSet.value.parent,
);

/// What a version is called, and where it is.
///
/// Two things a reader of a change on Gerrit needs to tell apart: whether
/// the server knows this version, and whether the commit is in this clone.
///
/// The name answers the first. Gerrit owns the numbering of a change it
/// knows, and a version it never saw is not a patch set of it: calling it
/// one puts a number on the screen that means nothing to anybody reading the
/// same change on the server.
///
/// The mark after the date answers the second, and only when the answer is
/// no. A version that is here needs nothing done to it, and a line that
/// reads the same on every version says nothing at all.
function label(set: PatchSet): string {
  const when = set.createdAt ? set.createdAt.slice(0, 10) : '';
  const name = props.gerrit && !set.gerritRef ? 'Local' : `Patchset ${set.number}`;
  const where = set.available ? '' : ' · not fetched';
  const count = remarkCount([set]);
  const remarks = count ? ` · ${count}` : '';

  return `${name} | ${set.commit.slice(0, 7)} ${when}${where}${remarks}`;
}

/// The newest older version that holds Gerrit remarks, when the version on
/// the screen holds none. A remark shows only on its own version, so the
/// reader of a newer one sees nothing and must be told where they are. A
/// newer version is never offered: it would stand on the left, and Gerrit
/// reads a version only against an older one. A thread that waits is
/// carried to the newer versions, so a version whose threads all wait is
/// no reason to speak.
const elsewhere = computed(() => {
  const shown = target.value;
  if (!shown || shown.posted) {
    return undefined;
  }
  const holding = props.sets.filter((s) => older(s, shown) && hidden(s) !== null);
  return holding[holding.length - 1];
});

/// The threads of an older version that the version on the screen does not
/// show: over REST, the resolved ones; over ssh, all of them.
function hidden(set: PatchSet): string | null {
  if (set.unresolved === undefined) {
    return remarkCount([set]);
  }
  return remarkCount([{ ...set, posted: set.posted - set.unresolved, unresolved: 0 }]);
}

const showing = computed(() => elsewhere.value && props.against === `ps:${elsewhere.value.number}`);

/// The hash just copied, for a moment, so the click says it worked. Kept as
/// a hash: the check must not stay on another version picked meanwhile.
const copiedHash = ref<string | null>(null);
const copied = computed(() => copiedHash.value === target.value?.commit);
let copiedFor: ReturnType<typeof setTimeout> | undefined;
onBeforeUnmount(() => clearTimeout(copiedFor));

/// Copy the hash of the version on the right.
async function copyHash(commit: string) {
  try {
    await navigator.clipboard.writeText(commit);
  } catch {
    // No clipboard outside a secure context. The title still shows the hash.
    return;
  }
  copiedHash.value = commit;
  clearTimeout(copiedFor);
  copiedFor = setTimeout(() => (copiedHash.value = null), 1500);
}

function pickBase(select: HTMLSelectElement) {
  const value = select.value;
  const set = props.sets.find((s) => value === `ps:${s.number}`);
  // A version that is not in this clone cannot be read on either side. The
  // selector goes back to the version that is read: a fetch that fails
  // renders nothing, and would leave the other name there.
  if (set && !set.available) {
    select.value = props.against ?? 'parent';
    emit('fetch', set.number);
    return;
  }
  emit('open', reading.value, value === 'parent' ? undefined : value);
}

function pickTarget(select: HTMLSelectElement) {
  const number = Number(select.value);
  const set = props.sets.find((s) => s.number === number);
  if (set && !set.available) {
    select.value = String(reading.value);
    emit('fetch', number);
    return;
  }
  emit('open', number, props.against);
}
</script>

<template>
  <div v-if="sets.length > 1 || gerrit || merge || (always && sets.length > 0)" class="patch-bar">
    <label class="sr-only" for="base-of">Read against</label>
    <select
      id="base-of"
      class="picker"
      :value="against ?? 'parent'"
      @change="pickBase($event.target as HTMLSelectElement)"
    >
      <option value="parent">{{ first }}</option>
      <!-- A merge reads against each of its parents too. A commit with one
           parent has nothing more: its parent 1 is the base above. -->
      <option
        v-for="(parent, i) in merge ? parents : []"
        :key="parent"
        :value="`parent${i + 1}`"
        :title="parent"
      >
        Base | parent {{ i + 1 }} | {{ parent.slice(0, 7) }}
      </option>
      <option v-for="set in bases" :key="`b${set.number}`" :value="`ps:${set.number}`">
        {{ label(set) }}
      </option>
    </select>

    <span class="arrow">→</span>

    <label class="sr-only" for="read-set">Patch set to read</label>
    <select
      id="read-set"
      class="picker"
      :value="String(reading)"
      @change="pickTarget($event.target as HTMLSelectElement)"
    >
      <option v-for="set in targets" :key="`t${set.number}`" :value="String(set.number)">
        {{ label(set) }}
      </option>
    </select>
    <button
      v-if="target"
      type="button"
      class="copy-hash"
      :title="copied ? 'Copied' : `Copy ${target.commit}`"
      :aria-label="copied ? 'Copied' : 'Copy the commit hash'"
      @click="copyHash(target.commit)"
    >
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path :d="copied ? 'M3 8.5l3 3 7-7' : 'M5.5 5.5V2.5h8v8h-3M2.5 5.5h8v8h-8z'" />
      </svg>
    </button>

    <span v-if="rebased" class="rebased">
      These two versions sit on different bases. Lines
      <span class="rebase-swatch rebase-swatch-add">added</span> or
      <span class="rebase-swatch rebase-swatch-remove">removed</span> in these colours came with the
      rebase. A file with nothing else is not listed.
    </span>

    <span v-if="elsewhere && !showing" class="elsewhere">
      Gerrit holds {{ hidden(elsewhere) }} on Patchset {{ elsewhere.number }}, and none on this
      version.
      <button
        type="button"
        class="chip"
        :disabled="!elsewhere.available"
        :title="elsewhere.available ? '' : 'Fetch this patch set first'"
        @click="emit('open', reading, `ps:${elsewhere.number}`)"
      >
        Compare with Patchset {{ elsewhere.number }}
      </button>
    </span>
  </div>
</template>
