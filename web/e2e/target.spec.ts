// What the agent learns of the version that the reader reads.
//
// The worktree of the agent is not the series under review, so `qreview
// target` is how it knows what "this commit" means.

import { expect, test } from '@playwright/test';
import { openChange } from './act.ts';
import { start, type Running } from './server.ts';

let server: Running;

test.beforeEach(async () => {
  server = await start({ prev: true });
});
test.afterEach(() => server?.stop());

interface Target {
  reading: {
    key: string;
    commit: string;
    base: string | null;
    patchSet: number | null;
    subject: string;
  } | null;
  series: { key: string; commit: string; subject: string }[];
  head: string | null;
}

const target = () => JSON.parse(server.agent(['target'])) as Target;

test('the agent follows the change and the versions that the reader reads', async ({ page }) => {
  await page.goto(server.url);
  await openChange(page, /long: touch two places/);
  await expect.poll(() => target().reading?.subject).toMatch(/^long: touch two places/);
  expect(target().head).toMatch(/^[0-9a-f]{40}$/);

  await openChange(page, /net: retry the read/);
  await expect.poll(() => target().reading?.patchSet).toBe(2);
  const newest = target();
  const net = newest.series.find((change) => change.subject.startsWith('net: retry the read'));
  expect(newest.reading?.commit).toBe(net?.commit);

  // The newest version against the older one: the base is that version.
  await page.locator('#base-of').selectOption('ps:1');
  await expect.poll(() => target().reading?.base).not.toBe(newest.reading?.base);
  const older = target().reading?.base;

  // The older version itself.
  await page.locator('#base-of').selectOption('parent');
  await page.locator('#read-set').selectOption('1');
  await expect.poll(() => target().reading?.patchSet).toBe(1);
  expect(target().reading?.commit).toBe(older);
});
