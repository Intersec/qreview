// The sound that says the agent is done, in a browser that really decodes
// and plays. The page has the focus in every test.

import { expect, test, type Page } from '@playwright/test';
import { start, type Running } from './server.ts';

/// A tenth of a second of silence, as a WAV file of 8-bit samples.
function wav(): Uint8Array {
  const samples = 800;
  const file = Buffer.alloc(44 + samples, 128);
  file.write('RIFF', 0);
  file.writeUInt32LE(36 + samples, 4);
  file.write('WAVEfmt ', 8);
  file.writeUInt32LE(16, 16);
  file.writeUInt16LE(1, 20);
  file.writeUInt16LE(1, 22);
  file.writeUInt32LE(8000, 24);
  file.writeUInt32LE(8000, 28);
  file.writeUInt16LE(1, 32);
  file.writeUInt16LE(8, 34);
  file.write('data', 36);
  file.writeUInt32LE(samples, 40);
  return file;
}

let server: Running;

test.beforeEach(async ({ page }) => {
  server = await start({
    config: { sound: { answer: 'ding.wav' } },
    sounds: { 'ding.wav': wav() },
  });
  // Count what starts to play, and let it play.
  await page.addInitScript(() => {
    const played: string[] = [];
    Object.assign(window, { played });
    for (const [kind, node] of [
      ['tone', OscillatorNode],
      ['file', AudioBufferSourceNode],
    ] as const) {
      const real = node.prototype.start;
      node.prototype.start = function (this: AudioScheduledSourceNode, ...when: number[]) {
        played.push(kind);
        real.apply(this, when as [number]);
      };
    }
  });
  await page.goto(server.url);
  await expect(page.getByRole('button', { name: /long: touch two places/ })).toBeVisible();
  // A browser plays nothing before a click or a key.
  await page.getByRole('button', { name: /long: touch two places/ }).click();
});
test.afterEach(() => server?.stop());

const played = (page: Page) =>
  page.evaluate(() => (window as unknown as { played: string[] }).played);

test('an answer and the end of a fix each play their sound', async ({ page }) => {
  const api = (path: string) => new URL(path, server.url).href;
  const session = (await (await page.request.get(api('/api/session'))).json()) as {
    series: { changes: { key: string; subject: string }[] };
  };
  const key = session.series.changes.find((c) => c.subject.startsWith('long:'))!.key;
  const comments = api(`/api/changes/${key}/comments`);
  const line = { scope: 'line', file: 'src/long.c', side: 'new', startLine: 1 };
  const listen = () => page.request.get(api('/api/events?after=999999999&who=agent'));

  // A remark that nobody asked for is shown, and plays nothing.
  await page.request.post(comments, {
    data: { ...line, body: 'On my own.', author: 'agent' },
  });
  await expect(page.getByText('On my own.').first()).toBeVisible();
  expect(await played(page)).toEqual([]);

  await listen();
  const remark = (await (
    await page.request.post(comments, { data: { ...line, body: 'Why?', ask: true } })
  ).json()) as { id: string };
  await page.request.post(comments, {
    data: { scope: 'line', parent: remark.id, body: 'Because.', author: 'agent' },
  });
  await expect.poll(() => played(page)).toEqual(['file']);

  await listen();
  await page.request.post(api(`/api/changes/${key}/fix`));
  await page.request.post(comments, {
    data: { scope: 'line', parent: remark.id, body: 'Fixed.', author: 'agent' },
  });
  await listen();
  await expect.poll(() => played(page)).toEqual(['file', 'tone', 'tone', 'tone', 'tone']);
});

test('the switch is kept in the file of the user', async ({ page }) => {
  await page.getByRole('button', { name: '⚙' }).click();
  const panel = page.getByRole('dialog', { name: 'Preferences' });
  await panel.getByRole('button', { name: 'Play: Sound of an answer' }).click();
  await expect.poll(() => played(page)).toEqual(['file']);

  await panel.getByLabel('Play a sound when the agent is done').uncheck();
  await panel.getByRole('button', { name: 'Save', exact: true }).click();
  await page.reload();
  await page.getByRole('button', { name: '⚙' }).click();

  await expect(panel.getByLabel('Play a sound when the agent is done')).not.toBeChecked();
});
