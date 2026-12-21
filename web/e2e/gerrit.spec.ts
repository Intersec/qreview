// Everything the Gerrit path does, against a Gerrit that is a shell script.
//
// No socket is opened. A fake `ssh` first on the PATH answers the query from
// a recorded file and serves the fetch from a bare repository next door, so
// the tool runs exactly the code it runs against a real server.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { card, openChange, openFile } from './act.ts';
import { start, type Running } from './server.ts';

let server: Running;

test.beforeAll(async () => {
  server = await start({ gerrit: true });
});
test.afterAll(() => server?.stop());

test.beforeEach(async ({ page }) => {
  await page.goto(server.url);
  await openChange(page, /net: retry the read/);
});

test('the change carries the number the server gave it', async ({ page }) => {
  const info = page.locator('.change-info');

  await expect(info.getByRole('link', { name: '12321' })).toHaveAttribute(
    'href',
    'https://review.example.com/c/myproject/+/12321',
  );
  await expect(info).toContainText('myproject | main');
  await expect(info).toContainText('Active');
});

test('every version says whether the server has it, and whether we do', async ({ page }) => {
  const options = page.locator('#read-set option');

  await expect(options).toHaveCount(2);
  // The server knows both, so both carry the number the server gave. One of
  // them is not in this clone yet, and the other is.
  await expect(options.nth(0)).toContainText('Patchset 1');
  await expect(options.nth(0)).toContainText('not fetched');
  await expect(options.nth(1)).toContainText('Patchset 2');
  await expect(options.nth(1)).not.toContainText('not fetched');
});

test('opening a version that is on the server fetches it', async ({ page }) => {
  await page.locator('#read-set').selectOption('1');

  // The fetch runs, and the version stops saying it is elsewhere.
  await expect(page.locator('#read-set option').nth(0)).not.toContainText('not fetched', {
    timeout: 15000,
  });
});

test('the version being reviewed is the last one in the list', async ({ page }) => {
  // Patch set 1 is on the server and not here; patch set 2 is the commit
  // under review. The one being reviewed is what the list ends on, and what
  // the picker opens on.
  const options = page.locator('#read-set option');

  await expect(options.nth(1)).toContainText('Patchset 2');
  await expect(page.locator('#read-set')).toHaveValue('2');

  // Every version says when it was pushed or written, the server's included.
  await expect(options.nth(0)).toContainText(/\d{4}-\d{2}-\d{2}/);
  await expect(options.nth(1)).toContainText(/\d{4}-\d{2}-\d{2}/);
});

test('a remark on a version that Gerrit holds is staged for it, and counts as no work', async ({
  page,
}) => {
  await openFile(page, 'net.blk');
  await page.locator('td.gutter-comment[data-column="new"]').first().click();
  await page.getByRole('textbox').first().fill('A remark for the author.');
  await page.getByLabel('For Gerrit').check();
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  const staged = card(page, 'A remark for the author.');
  await expect(staged.locator('.talk-tag-gerrit')).toHaveText('for Gerrit');
  // A message to a colleague is no work for the agent, so nothing to copy.
  await expect(page.getByRole('button', { name: /^Copy this change/ })).toBeDisabled();

  // It comes back here with the same box, and counts again.
  await staged.getByLabel('For Gerrit').uncheck();
  await expect(staged.locator('.talk-tag-gerrit')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Copy this change · 1' })).toBeEnabled();
});

test('a remark on the newer of two patch sets can go to Gerrit, on its column only', async ({
  page,
}) => {
  // Gerrit holds the right column as the lines of patch set 2, whatever the
  // left column is. It holds no left column but the parent.
  // Patch set 1 is only on the server: fetch it before it can be a base.
  await page.locator('#read-set').selectOption('1');
  await expect(page.locator('#read-set option').nth(0)).not.toContainText('not fetched', {
    timeout: 15000,
  });
  await page.locator('#read-set').selectOption('2');
  await page.locator('#base-of').selectOption('ps:1');
  await openFile(page, 'net.blk');

  // The open box only: a card that another test left has its own For Gerrit.
  const box = page.locator('form.talk-box');

  await page.locator('td.gutter-comment[data-column="new"]').first().click();
  await expect(box.getByLabel('For Gerrit')).toBeVisible();
  await box.getByRole('button', { name: 'Cancel' }).click();
  await expect(box).toHaveCount(0);

  await page.locator('td.gutter-comment[data-column="old"]').first().click();
  await expect(box.getByRole('textbox')).toBeVisible();
  await expect(box.getByLabel('For Gerrit')).toHaveCount(0);
});

test.describe('the blame', () => {
  // The fake Gerrit holds the first commit of the history, which wrote every
  // line of net.blk but the one of the merge under the series.
  test.beforeEach(async ({ page }) => {
    await openFile(page, 'net.blk');
    await page.keyboard.press('b');
  });

  /// The cell of the blame on the row of a line of the left side.
  function blameOf(page: Page, line: number) {
    return page
      .locator('tr', { has: page.locator(`td.gutter[data-column="old"]:text-is("${line}")`) })
      .locator('td.blame');
  }

  test('a line of a commit that Gerrit holds opens it on Gerrit', async ({ page }) => {
    const link = blameOf(page, 1).getByRole('link');

    await expect(link).toHaveAttribute('href', 'https://review.example.com/c/myproject/+/12000');
    await expect(link).toHaveAttribute('target', '_blank');
    await blameOf(page, 1).hover();
    await expect(page.getByRole('tooltip')).toContainText('Click to open it on Gerrit');
  });

  test('a commit of the series opens in the review, Gerrit or not', async ({ page }) => {
    await expect(blameOf(page, 1).getByRole('link')).toHaveAttribute('target', '_blank');

    const review = blameOf(page, 3).getByRole('link');
    await expect(review).toHaveAttribute('href', /#change=/);
    await expect(review).not.toHaveAttribute('target');
  });

  test('the commits of a blame are one query', async ({ page }) => {
    // The link is there once the answer came, so the query is written down.
    await expect(blameOf(page, 1).getByRole('link')).toBeVisible();
    const log = readFileSync(join(server.fixture.bin!, 'queries.log'), 'utf8');
    const asked = log.split('\n').filter((line) => line.includes('commit:'));

    // The merge is a change of the series, so only the first commit of the
    // history is asked about. Each test loads the page again, and the
    // server still asks only once for the run.
    expect(asked).toHaveLength(1);
    expect(asked[0]).toMatch(/\(commit:[0-9a-f]{40}\) project:myproject/);
  });
});

test.describe('the query the start sends', () => {
  // Its own server: this suite reads the queries a start sends, and nothing
  // must have opened a change on it first. `--prev` names an older version,
  // which is what makes a change worth asking the server about.
  let batched: Running;

  test.beforeAll(async () => {
    batched = await start({ gerrit: true, prev: true });
  });
  test.afterAll(() => batched?.stop());

  test('the whole series is asked for in one query', () => {
    // The round trip is what a query costs, not the question. Asking per
    // change spent it on every change of the series.
    const log = readFileSync(join(batched.fixture.bin!, 'queries.log'), 'utf8');
    const asked = log.split('\n').filter((line) => line.trim() !== '');

    // The three changes of the series, in one group, so the project still
    // holds for every one of them.
    const group = asked.filter((line) => /\(change:[^\s)]+( OR change:[^\s)]+){2}\)/.test(line));
    expect(group).toHaveLength(1);
    expect(group[0]).toContain('project:myproject');

    // The other query the start may send is rule 6 of the series: no base
    // resolved in the clone, so Gerrit is asked which branch the newest
    // change is on. It asks about that change and no other.
    for (const line of asked.filter((line) => !group.includes(line))) {
      expect(line).toMatch(/\(change:[^\s)]+\)/);
    }
    expect(asked.length).toBeLessThanOrEqual(2);
  });

  test('no query names a branch', () => {
    // A clone cannot read the branch a change was pushed to, and a query
    // filtered on the wrong one matches nothing at all.
    const log = readFileSync(join(batched.fixture.bin!, 'queries.log'), 'utf8');

    expect(log).not.toContain('branch:');
  });
});
