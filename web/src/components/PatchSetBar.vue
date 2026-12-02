<script setup lang="ts">
import { computed } from 'vue';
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
}>();
const emit = defineEmits<{ open: [ps: number | undefined, base?: string]; fetch: [ps: number] }>();

const merge = computed(() => props.parents.length > 1);

/// What the default base reads as. On a merge it is the auto-merge, which
/// is the conflict resolution and nothing that was reviewed elsewhere.
const first = computed(() => (merge.value ? 'Base | the auto-merge' : 'Base | its parent'));

const last = computed(() => props.sets[props.sets.length - 1]?.number);
const reading = computed(() => props.current ?? last.value);

const target = computed(() => props.sets.find((s) => s.number === reading.value));
const baseSet = computed(() => {
  const number = Number(props.against?.replace('ps:', ''));
  return Number.isFinite(number) ? props.sets.find((s) => s.number === number) : undefined;
});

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
  const older = props.sets.filter((s) => s.number < shown.number && hidden(s) !== null);
  return older[older.length - 1];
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

function pickBase(value: string) {
  emit('open', reading.value, value === 'parent' ? undefined : value);
}

function pickTarget(value: string) {
  const number = Number(value);
  const set = props.sets.find((s) => s.number === number);
  if (set && !set.available) {
    emit('fetch', number);
    return;
  }
  emit('open', number, props.against);
}
</script>

<template>
  <div v-if="sets.length > 1 || gerrit || merge" class="patch-bar">
    <label class="sr-only" for="base-of">Read against</label>
    <select
      id="base-of"
      class="picker"
      :value="against ?? 'parent'"
      @change="pickBase(($event.target as HTMLSelectElement).value)"
    >
      <option value="parent">{{ first }}</option>
      <option
        v-for="(parent, i) in parents"
        :key="parent"
        :value="`parent${i + 1}`"
        :title="parent"
      >
        Base | parent {{ i + 1 }} | {{ parent.slice(0, 7) }}
      </option>
      <option
        v-for="set in sets.filter((s) => s.number !== reading)"
        :key="`b${set.number}`"
        :value="`ps:${set.number}`"
      >
        {{ label(set) }}
      </option>
    </select>

    <span class="arrow">→</span>

    <label class="sr-only" for="read-set">Patch set to read</label>
    <select
      id="read-set"
      class="picker"
      :value="String(reading)"
      @change="pickTarget(($event.target as HTMLSelectElement).value)"
    >
      <option v-for="set in sets" :key="`t${set.number}`" :value="String(set.number)">
        {{ label(set) }}
      </option>
    </select>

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
