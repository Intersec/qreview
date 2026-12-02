// The threads of Gerrit over REST, with their ids, their replies and their
// state, from a Gerrit that is a shell script. The fake `curl` answers the
// comments of the change from the file this suite writes.

import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from '@playwright/test';
import { openChange, openFile } from './act.ts';
import { GERRIT_THREADS } from './fixture.ts';
import { start, type Running } from './server.ts';

let server: Running;

test.beforeAll(async () => {
  server = await start({ gerrit: true });
  writeFileSync(
    join(server.fixture.bin!, 'comments.json'),
    `)]}'\n${JSON.stringify(GERRIT_THREADS)}\n`,
  );
});
test.afterAll(() => server?.stop());

test.beforeEach(async ({ page }) => {
  await page.goto(server.url);
  await openChange(page, /net: retry the read/);
  await openFile(page, 'net.blk');
});

test('a thread of Gerrit holds its replies, and says it waits', async ({ page }) => {
  const thread = page.locator('.posted-box', { hasText: 'Where does this loop stop?' });

  await expect(thread).toContainText('unresolved');
  await expect(thread.locator('.talk-reply')).toHaveText(/At the first error\./);
  // The reply stands in its thread, not in a card of its own.
  await expect(page.locator('.posted-box', { hasText: 'At the first error.' })).toHaveCount(1);
});

test('a thread on a range marks the characters it covers', async ({ page }) => {
  const cell = page.locator('td.code-cell[data-side="new"][data-line="3"]');
  await expect(cell.locator('.in-range')).toHaveText('for');
});

test('the patch set counts threads by state, as Gerrit does', async ({ page }) => {
  // ask1 and its reply are one thread. ok1 is the only resolved one.
  await expect(page.locator('option', { hasText: 'Patchset 2' })).toContainText(
    '3 unresolved, 1 resolved',
  );
});

test('a resolved thread folds, and opens on a click', async ({ page }) => {
  const thread = page.locator('.posted-box', { hasText: 'Rename this function.' });

  await expect(thread).toHaveClass(/talk-folded/);
  await thread.getByRole('button', { name: /Jane Reviewer/ }).click();
  await expect(thread).not.toHaveClass(/talk-folded/);
});

test('a remark on the parent stands under the line it removed', async ({ page }) => {
  const removed = page.locator('tr', {
    has: page.locator('td.gutter[data-column="old"]:text-is("3")'),
  });
  const under = page.locator('tr:has(td.gutter[data-column="old"]:text-is("3")) + tr.talk');

  await expect(removed).toContainText('return recvmsg(fd);');
  await expect(under).toContainText('This return was the only exit.');
});

test('the ssh answer stands back when REST answers', async ({ page }) => {
  // The ssh answer holds other remarks on this patch set: REST replaces them.
  await expect(page.getByText('It still never stops.')).toHaveCount(0);
});

test('a thread that waits is work: the counts and the export hold it', async ({ page }) => {
  // Two threads wait on this change, one on each side. The third is
  // resolved, and the fourth is a question of the reader.
  await expect(page.getByRole('button', { name: /^Fix this change · 2/ })).toBeVisible();

  const text = server.agent(['export']);
  expect(text).toContain('Remark from Jane Reviewer on Gerrit: Where does this loop stop?');
  expect(text).toContain('Reply from Test Author on Gerrit: At the first error.');
  expect(text).not.toContain('Rename this function.');
  // An unresolved question of the reader waits for the author.
  expect(text).not.toContain('Can this read block?');
});

test('the threads that wait come first in the pane, and the series row counts them', async ({
  page,
}) => {
  const pane = page.locator('.comment-list');
  const first = pane.locator('.list-group').first();
  await expect(first.locator('.tag-gerrit')).toHaveText('Gerrit');
  await expect(first.locator('.list-row')).toHaveCount(2);
  await expect(first).toContainText('Where does this loop stop?');
  await expect(first).not.toContainText('Rename this function.');
  await expect(first).not.toContainText('Can this read block?');

  const row = page.locator('nav li', { hasText: 'net: retry the read' });
  await expect(row.locator('.count-gerrit')).toHaveText('· 2 Gerrit');
});

test('a thread that holds a staged reply stays open, even done', async ({ page }) => {
  const thread = page.locator('.posted-box', { hasText: 'Rename this function.' });
  await thread.getByRole('button', { name: /Jane Reviewer/ }).click();
  await thread.getByRole('button', { name: 'Reply' }).click();
  await thread.getByRole('textbox').fill('Renamed.');
  await thread.getByLabel('For Gerrit').check();
  await thread.getByRole('button', { name: 'Save', exact: true }).click();

  await page.reload();
  await openChange(page, /net: retry the read/);
  await openFile(page, 'net.blk');
  await expect(thread).not.toHaveClass(/talk-folded/);
  await expect(thread.locator('.talk-tag-gerrit')).toHaveText('for Gerrit');
  await thread.getByRole('button', { name: 'Delete' }).click();
});
