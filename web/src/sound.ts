// The sounds that say the agent is done.
//
// The reader goes to do something else, so a sound plays whether the page
// has the focus or not. The bundled sounds are notes that the page plays
// itself, so they need no file. The others are files of the user.

import type { Sound } from '@/api/types';

/// Frequency in hertz, start and length in seconds.
type Note = [number, number, number];

/// The names are the ones of `BUNDLED` in sound.rs; a test there reads them
/// from this list.
const TUNES: Record<string, Note[]> = {
  chime: [
    [659, 0, 0.5],
    [988, 0.14, 0.9],
  ],
  fanfare: [
    [523, 0, 0.3],
    [659, 0.13, 0.3],
    [784, 0.26, 0.3],
    [1047, 0.39, 1.1],
  ],
  bell: [
    [880, 0, 1.5],
    [2217, 0, 0.6],
  ],
  knock: [
    [196, 0, 0.16],
    [196, 0.18, 0.2],
  ],
};

/// What plays when a file of the user does not decode.
const FALLBACK = { answer: 'chime', fix: 'fanfare' };

/// A browser that blocks sound leaves the start waiting with no answer.
const BLOCKED_AFTER = 1000;

/// How long one tab keeps the others quiet. Each tab learns of the same
/// event in its own time, after it read the change again.
const ONE_TAB = 3000;

let context: AudioContext | undefined;
let playing = 0;

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/// Start the audio. False when the browser refuses: it wants a click or a
/// key on the page first.
async function awake(): Promise<AudioContext | null> {
  if (typeof AudioContext === 'undefined') {
    return null;
  }
  try {
    context ??= new AudioContext();
    await Promise.race([context.resume(), wait(BLOCKED_AFTER)]);
  } catch {
    return null;
  }
  return context.state === 'running' ? context : null;
}

/// Open the audio on the click that starts work for the agent: Safari lets
/// a page play later only what a click opened.
export function unlock() {
  void awake().then(rest);
}

/// An open context holds the audio device, so it sleeps between two sounds.
function rest() {
  if (!playing) {
    void context?.suspend().catch(() => {});
  }
}

function playTune(audio: AudioContext, notes: Note[]): Promise<void> {
  const now = audio.currentTime + 0.05;
  for (const [pitch, start, length] of notes) {
    const tone = audio.createOscillator();
    const volume = audio.createGain();
    tone.frequency.value = pitch;
    // A soft attack and a long fall: a gate would click.
    volume.gain.setValueAtTime(0.0001, now + start);
    volume.gain.exponentialRampToValueAtTime(0.2, now + start + 0.012);
    volume.gain.exponentialRampToValueAtTime(0.0001, now + start + length);
    tone.connect(volume).connect(audio.destination);
    tone.start(now + start);
    tone.stop(now + start + length);
  }
  const end = Math.max(...notes.map(([, start, length]) => start + length));
  return wait((end + 0.1) * 1000);
}

async function playFile(audio: AudioContext, name: string): Promise<void> {
  const answer = await fetch(`/api/sounds/${encodeURIComponent(name)}`, {
    credentials: 'same-origin',
  });
  if (!answer.ok) {
    throw new Error(`the server answered ${answer.status}`);
  }
  const source = audio.createBufferSource();
  source.buffer = await audio.decodeAudioData(await answer.arrayBuffer());
  source.connect(audio.destination);
  await new Promise<void>((resolve) => {
    source.onended = () => resolve();
    source.start();
  });
}

async function play(audio: AudioContext, name: string, what: keyof typeof FALLBACK) {
  playing += 1;
  try {
    const tune = TUNES[name];
    if (tune) {
      await playTune(audio, tune);
      return;
    }
    try {
      await playFile(audio, name);
    } catch (error) {
      console.warn(`qreview: cannot play ${name}`, error);
      await playTune(audio, TUNES[FALLBACK[what]]);
    }
  } finally {
    playing -= 1;
    rest();
  }
}

/// Play a sound from the preferences, for the reader to choose.
export async function preview(name: string, what: keyof typeof FALLBACK) {
  const audio = await awake();
  if (audio) {
    await play(audio, name, what);
  }
}

/// Play the sound of an event, in one tab only. True when a tab plays it, so
/// the notification of the browser can stay silent.
export async function ring(
  what: keyof typeof FALLBACK,
  sound: Sound | undefined,
): Promise<boolean> {
  if (!sound?.enabled || sound[what] === 'none') {
    return false;
  }
  const audio = await awake();
  if (!audio) {
    return false;
  }
  if (!navigator.locks) {
    void play(audio, sound[what], what);
    return true;
  }
  void navigator.locks.request(`qreview.sound.${what}`, { ifAvailable: true }, async (lock) => {
    if (lock) {
      await Promise.all([play(audio, sound[what], what), wait(ONE_TAB)]);
    } else {
      rest();
    }
  });
  return true;
}
