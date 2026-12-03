<script setup lang="ts">
// The agent that the server started, in a real terminal.
//
// The server carries bytes and nothing else, so the agent looks exactly as
// it does in a terminal, whatever its vendor. xterm.js is loaded on the
// first open: a reader who never opens the pane never pays for it.

import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { Terminal } from '@xterm/xterm';
import type { FitAddon } from '@xterm/addon-fit';

import { api } from '@/api/client';
import type { AgentStatus, ProcessState } from '@/api/types';
import { terminalTheme } from '@/terminal';

const props = defineProps<{
  /// The state that the events carry. A change reads the status again.
  process: ProcessState;
  /// The server stopped: nothing to reconnect to.
  stopped: boolean;
  /// Changes when the theme changes, so the terminal takes its colors.
  themeKey: string;
}>();
const emit = defineEmits<{ close: [] }>();

const status = ref<AgentStatus | null>(null);
const failure = ref<string | null>(null);
const busy = ref(false);
const host = ref<HTMLElement | null>(null);

let term: Terminal | null = null;
let fit: FitAddon | null = null;
let socket: WebSocket | null = null;
let resizing: ResizeObserver | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let gone = false;
const encoder = new TextEncoder();

const running = computed(() => status.value?.state === 'running');
const command = computed(() => status.value?.command?.join(' ') ?? '');
const label = computed(() => {
  const now = status.value;
  switch (now?.state) {
    case 'running':
      return 'Running';
    case 'exited':
      return now.code === null
        ? `Stopped${now.reason ? ` (${now.reason})` : ''}`
        : `Exited with code ${now.code}`;
    case 'failed':
      return 'Failed to start';
    default:
      return 'Not started';
  }
});

async function readStatus() {
  try {
    status.value = await api.agentStatus();
  } catch {
    // The banner of a stopped server says it already.
  }
}

async function act(what: 'start' | 'stop' | 'restart') {
  busy.value = true;
  failure.value = null;
  try {
    if (what !== 'start') {
      status.value = await api.agentStop();
    }
    if (what !== 'stop') {
      status.value = await api.agentStart();
      focus();
    }
  } catch (error) {
    failure.value = error instanceof Error ? error.message : String(error);
  } finally {
    busy.value = false;
  }
}

/// What the reader typed while the stream opened. The agent gets it then.
let queued: (string | Uint8Array<ArrayBuffer>)[] = [];

function send(data: string | Uint8Array<ArrayBuffer>) {
  if (socket?.readyState === WebSocket.OPEN) {
    socket.send(data);
  } else if (typeof data !== 'string') {
    queued.push(data);
  }
}

function sendSize() {
  if (term) {
    send(JSON.stringify({ resize: { cols: term.cols, rows: term.rows } }));
  }
}

function connect() {
  if (gone || props.stopped) {
    return;
  }
  socket = new WebSocket(api.agentTty());
  socket.binaryType = 'arraybuffer';
  socket.onopen = () => {
    // The server sends the kept screen first: draw it on a clean one.
    term?.reset();
    sendSize();
    for (const keys of queued) {
      socket?.send(keys);
    }
    queued = [];
  };
  socket.onmessage = (message) => {
    if (typeof message.data === 'string') {
      if ((JSON.parse(message.data) as { reset?: boolean }).reset) {
        term?.reset();
      }
      return;
    }
    term?.write(new Uint8Array(message.data as ArrayBuffer));
  };
  socket.onclose = () => {
    socket = null;
    if (!gone && !props.stopped) {
      retry = setTimeout(connect, 1000);
    }
  };
}

function applyTheme() {
  if (term) {
    term.options.theme = terminalTheme(getComputedStyle(document.documentElement));
  }
}

/// The reader asked for the keyboard before xterm loaded.
let wantsFocus = false;

/// Put the keyboard in the terminal.
function focus() {
  wantsFocus = term === null;
  void nextTick(() => term?.focus());
}

defineExpose({ focus });

onMounted(async () => {
  void readStatus();
  const [{ Terminal }, { FitAddon }] = await Promise.all([
    import('@xterm/xterm'),
    import('@xterm/addon-fit'),
    import('@xterm/xterm/css/xterm.css'),
  ]);
  if (gone || !host.value) {
    return;
  }
  const style = getComputedStyle(document.documentElement);
  term = new Terminal({
    cursorBlink: true,
    fontFamily: style.getPropertyValue('--code-font').trim() || 'monospace',
    fontSize: 13,
    scrollback: 5000,
    allowProposedApi: false,
    theme: terminalTheme(style),
  });
  fit = new FitAddon();
  term.loadAddon(fit);
  term.open(host.value);
  term.onData((data) => send(encoder.encode(data)));
  term.onBinary((data) => send(Uint8Array.from(data, (c) => c.charCodeAt(0))));
  term.onResize(sendSize);
  resizing = new ResizeObserver(() => fit?.fit());
  resizing.observe(host.value);
  fit.fit();
  connect();
  if (wantsFocus) {
    term.focus();
  }
});

onBeforeUnmount(() => {
  gone = true;
  clearTimeout(retry);
  resizing?.disconnect();
  socket?.close();
  term?.dispose();
});

watch(() => props.process, readStatus);
watch(
  () => props.themeKey,
  () => void nextTick(applyTheme),
);
// A system theme follows the system, with no change of the configuration.
const dark = window.matchMedia?.('(prefers-color-scheme: dark)');
const onScheme = () => applyTheme();
onMounted(() => dark?.addEventListener('change', onScheme));
onBeforeUnmount(() => dark?.removeEventListener('change', onScheme));
</script>

<template>
  <aside class="agent-pane" aria-label="The agent">
    <header class="agent-head">
      <span class="agent-dot" :class="`is-${status?.state ?? 'absent'}`" aria-hidden="true"></span>
      <span class="agent-state" role="status">{{ label }}</span>
      <code class="agent-command" :title="command">{{ command }}</code>
      <span class="agent-actions">
        <button
          v-if="!running"
          type="button"
          class="chip"
          :disabled="busy || !status?.command"
          @click="act('start')"
        >
          {{ status?.state === 'absent' ? 'Start' : 'Start again' }}
        </button>
        <template v-else>
          <button type="button" class="chip" :disabled="busy" @click="act('restart')">
            Restart
          </button>
          <button type="button" class="chip" :disabled="busy" @click="act('stop')">Stop</button>
        </template>
        <button
          type="button"
          class="chip"
          aria-label="Hide the agent pane"
          title="Hide the pane. The agent goes on"
          @click="emit('close')"
        >
          ×
        </button>
      </span>
    </header>
    <p v-if="failure" role="alert" class="agent-error">{{ failure }}</p>
    <p v-else-if="status?.state === 'failed'" role="alert" class="agent-error">
      {{ status.reason }}
    </p>
    <div ref="host" class="agent-term" @click="focus"></div>
  </aside>
</template>
