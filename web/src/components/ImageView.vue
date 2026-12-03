<script setup lang="ts">
// The image of a change, drawn: the old version and the new one, side by
// side, each with its size, as Gerrit shows it.
//
// Both come from the object database through the blob route. The page reads
// the bytes, rather than leave them to an `<img>`, so it can say their size
// and why the server refused an image. An `<img>` runs no script of an SVG.
// See `roadmap/design.md` section 3.9.

import { onBeforeUnmount, ref, watch } from 'vue';
import type { FileDiff, Side } from '@/api/types';

const props = defineProps<{
  diff: FileDiff;
  /// Where a side of the image is fetched, by its path on that side.
  url: (path: string, side: Side) => string;
}>();

interface Version {
  side: Side;
  label: string;
  /// The object address of the bytes, once they are here.
  src: string | null;
  bytes: number;
  width: number;
  height: number;
  /// Why there is no picture: the answer of the server, or of the browser.
  failed: string | null;
}

const versions = ref<Version[]>([]);
/// Each load counts. An answer that comes after the reader moved on is
/// dropped, so a slow image never lands on another file.
let round = 0;

function release() {
  for (const version of versions.value) {
    if (version.src) {
      URL.revokeObjectURL(version.src);
    }
  }
}

async function fetchSide(version: Version, path: string, at: number) {
  try {
    const response = await fetch(props.url(path, version.side));
    if (!response.ok) {
      const body = await response.json().catch(() => null);
      throw new Error(body?.error?.message ?? `The server answered ${response.status}.`);
    }
    const blob = await response.blob();
    if (at !== round) {
      return;
    }
    version.bytes = blob.size;
    version.src = URL.createObjectURL(blob);
  } catch (e) {
    if (at === round) {
      version.failed = e instanceof Error ? e.message : String(e);
    }
  }
}

function load() {
  release();
  const at = ++round;
  const { status, path, oldPath } = props.diff;
  const sides: [Side, string, string][] = [];
  if (status !== 'added') {
    sides.push(['old', oldPath ?? path, 'Old']);
  }
  if (status !== 'deleted') {
    sides.push(['new', path, 'New']);
  }
  versions.value = sides.map(([side, , label]) => ({
    side,
    label,
    src: null,
    bytes: 0,
    width: 0,
    height: 0,
    failed: null,
  }));
  versions.value.forEach((version, i) => void fetchSide(version, sides[i][1], at));
}

function measured(version: Version, event: Event) {
  const img = event.target as HTMLImageElement;
  version.width = img.naturalWidth;
  version.height = img.naturalHeight;
}

function broken(version: Version) {
  version.failed = 'The browser cannot draw this image.';
}

/// What a reader compares: the pixels, then the bytes.
function facts(version: Version): string {
  const bytes = `${version.bytes.toLocaleString('en-US')} bytes`;
  // An SVG without a width or a height has no size in pixels.
  return version.width > 0 ? `${version.width} × ${version.height} px · ${bytes}` : bytes;
}

watch(() => props.diff, load, { immediate: true });
onBeforeUnmount(() => {
  round++;
  release();
});
</script>

<template>
  <div class="image-view">
    <figure v-for="version in versions" :key="version.side" :data-side="version.side">
      <figcaption>
        <span class="image-label">{{ version.label }}</span>
        <span v-if="version.src && !version.failed" class="quiet image-facts">{{
          facts(version)
        }}</span>
      </figcaption>
      <p v-if="version.failed" class="note warn">{{ version.failed }}</p>
      <p v-else-if="!version.src" class="note">Reading the image…</p>
      <div v-else class="image-frame">
        <img
          :src="version.src"
          :alt="`${version.label} version of ${diff.path}`"
          @load="measured(version, $event)"
          @error="broken(version)"
        />
      </div>
    </figure>
  </div>
</template>
