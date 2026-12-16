// @vitest-environment jsdom
//
// When a sound plays, and when the page keeps quiet.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Sound } from '@/api/types';

const started: string[] = [];
let blocked = false;

class FakeAudio {
  state = 'suspended';
  currentTime = 0;
  destination = {};
  resume() {
    if (blocked) {
      return new Promise<void>(() => {});
    }
    this.state = 'running';
    return Promise.resolve();
  }
  suspend() {
    this.state = 'suspended';
    return Promise.resolve();
  }
  createGain() {
    const gain = { setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() };
    return { gain, connect: (next: unknown) => next };
  }
  createOscillator() {
    const frequency = { value: 0 };
    return {
      frequency,
      connect: (next: unknown) => next,
      start: () => started.push(`tone ${frequency.value}`),
      stop: vi.fn(),
    };
  }
  createBufferSource() {
    const source = {
      buffer: null,
      onended: () => {},
      connect: vi.fn(),
      start: () => {
        started.push('file');
        source.onended();
      },
    };
    return source;
  }
  decodeAudioData(data: ArrayBuffer) {
    return data.byteLength ? Promise.resolve({}) : Promise.reject(new Error('not a sound'));
  }
}

const SOUND: Sound = {
  enabled: true,
  answer: 'chime',
  fix: 'ding.mp3',
  bundled: [],
  files: ['ding.mp3'],
};

/// A fresh module: it keeps its audio context between two sounds.
async function load() {
  vi.resetModules();
  return import('./sound');
}

function serves(bytes: number) {
  const fetched = vi.fn(async () => new Response(new Uint8Array(bytes)));
  vi.stubGlobal('fetch', fetched);
  return fetched;
}

beforeEach(() => {
  started.length = 0;
  blocked = false;
  vi.useFakeTimers();
  vi.stubGlobal('AudioContext', FakeAudio);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('the sound of the agent', () => {
  it('plays while the reader looks at the page', async () => {
    vi.spyOn(document, 'hasFocus').mockReturnValue(true);
    const { ring } = await load();

    expect(await ring('answer', SOUND)).toBe(true);

    expect(started).toEqual(['tone 659', 'tone 988']);
  });

  it('keeps quiet when the reader turned it off', async () => {
    const { ring } = await load();

    expect(await ring('answer', { ...SOUND, enabled: false })).toBe(false);
    expect(await ring('answer', { ...SOUND, answer: 'none' })).toBe(false);

    expect(started).toEqual([]);
  });

  it('plays the file of the user', async () => {
    const fetched = serves(8);
    const { ring } = await load();

    await ring('fix', SOUND);
    await vi.advanceTimersByTimeAsync(10);

    expect(fetched).toHaveBeenCalledWith('/api/sounds/ding.mp3', expect.anything());
    expect(started).toEqual(['file']);
  });

  it('plays the bundled sound when the file does not decode', async () => {
    serves(0);
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const { ring } = await load();

    await ring('fix', SOUND);
    await vi.advanceTimersByTimeAsync(10);

    expect(started[0]).toBe('tone 523');
  });

  it('gives up when the browser blocks the sound', async () => {
    blocked = true;
    const { ring } = await load();

    const rang = ring('answer', SOUND);
    await vi.advanceTimersByTimeAsync(1000);

    expect(await rang).toBe(false);
    expect(started).toEqual([]);
  });

  it('keeps quiet when another tab plays it', async () => {
    const request = (_name: string, _options: object, take: (lock: null) => unknown) => take(null);
    vi.stubGlobal('navigator', { locks: { request } });
    const { ring } = await load();

    expect(await ring('answer', SOUND)).toBe(true);

    expect(started).toEqual([]);
  });
});
