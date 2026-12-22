// The Gerrit-like layout: the change page of Gerrit, with a diff under its
// row, and the page of one file, as the diff page of Gerrit.
//
// The layout is a preference, and every test here writes a remark or a
// preference, so each test has a server of its own.

import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from '@playwright/test';
import { card, openChange } from './act.ts';
import { GERRIT_THREADS } from './fixture.ts';
import { start, type Running } from './server.ts';

let server: Running;

test.afterEach(() => server?.stop());

test.describe('in the Gerrit-like layout', () => {
  test.beforeEach(async ({ page }) => {
    server = await start({ gerrit: true, config: { ui: { layout: 'gerrit-like' } } });
    await page.goto(server.url);
    await openChange(page, /net: retry the read/);
  });

  test('the change page holds the info, the message and the series', async ({ page }) => {
    const head = page.locator('.change-head');

    await expect(head.locator('.change-box')).toContainText('12321');
    await expect(head.locator('.change-box')).toContainText('myproject | main');
    await expect(head.locator('.commit-message')).toContainText('net: retry the read');
    // The change being read is the one the arrow marks in the chain.
    await expect(head.locator('.relation-chain li.is-picked')).toContainText('net: retry the read');
    // The left pane starts closed, as on Gerrit.
    await expect(page.locator('.side')).toHaveCount(0);
  });

  test('the file pane stands on the page of a file, and each page keeps its choice', async ({
    page,
  }) => {
    const pane = page.locator('nav.side');
    const toggle = page.getByRole('button', { name: 'The files' });
    await page
      .locator('.work .file-row', { hasText: 'net.blk' })
      .getByRole('button', { name: /net\.blk/ })
      .click();
    // It holds the files, not the series of the classic layout.
    await expect(pane).toContainText('Files');
    await expect(pane).not.toContainText('Series');
    await expect(pane.locator('.file-row.is-picked')).toContainText('net.blk');

    // The change page lists the files already: no pane there.
    await page.keyboard.press('u');
    await expect(page.locator('.change-page')).toBeVisible();
    await expect(pane).toHaveCount(0);

    // Open on the change page, closed on the page of a file: both stick.
    await toggle.click();
    await expect(pane).toBeVisible();
    await pane.locator('.file-row', { hasText: 'net.blk' }).click();
    await expect(page.locator('.file-head-bar')).toBeVisible();
    await toggle.click();
    await expect(pane).toHaveCount(0);

    await page.reload();
    await expect(page.locator('.file-head-bar')).toBeVisible();
    await expect(pane).toHaveCount(0);
    await page.keyboard.press('u');
    await expect(page.locator('.change-page')).toBeVisible();
    await expect(pane).toBeVisible();
  });

  test('the file pane lists the comments, and a row opens the page of its file', async ({
    page,
  }) => {
    const row = page.locator('.work .file-row', { hasText: 'net.blk' });
    await row.click();
    await page.locator('.inline-diff td.gutter-comment').first().click();
    await page.getByRole('textbox').first().fill('From the pane.');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(card(page, 'From the pane.')).toBeVisible();
    await row.click();
    await expect(page.locator('.inline-diff')).toHaveCount(0);

    await page.getByRole('button', { name: 'The files' }).click();
    const list = page.locator('nav.side .comment-list');
    await list.getByText('From the pane.').click();

    await expect(page.locator('.file-head-bar').getByLabel('File')).toHaveValue('src/net.blk');
    await expect(
      page.locator('.diff-slot').getByRole('article').filter({ hasText: 'From the pane.' }),
    ).toBeVisible();
  });

  test('/ goes to the filter of the file pane, and stays on the page', async ({ page }) => {
    await page
      .locator('.work .file-row', { hasText: 'net.blk' })
      .getByRole('button', { name: /net\.blk/ })
      .click();
    await expect(page.locator('.file-head-bar')).toBeVisible();

    await page.keyboard.press('/');
    await expect(page.locator('nav.side .file-filter')).toBeFocused();
    await expect(page.locator('.file-head-bar')).toBeVisible();
  });

  test('the change page scrolls inside itself, and the top bar stays', async ({ page }) => {
    // So short that the patch bar, and its hidden labels, start below it.
    await page.setViewportSize({ width: 1280, height: 300 });
    await page.locator('.work .file-row', { hasText: 'net.blk' }).click();
    await expect(page.locator('.inline-diff .file-bar h2')).toContainText('net.blk');

    // Only the change page scrolls. The document has nothing to scroll, so
    // the wheel at the end of the page leaves the top bar in its place.
    const overflow = await page.evaluate(
      () => document.documentElement.scrollHeight - window.innerHeight,
    );
    expect(overflow).toBeLessThanOrEqual(0);
  });

  test('no file opens by itself, and a row opens its diff under it', async ({ page }) => {
    const row = page.locator('.work .file-row', { hasText: 'net.blk' });
    await expect(row).toBeVisible();
    await expect(page.locator('.inline-diff')).toHaveCount(0);

    await row.click();
    await expect(row.getByRole('button', { name: 'Collapse' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    await expect(page.locator('.inline-diff .file-bar h2')).toContainText('net.blk');

    // The same row closes it, and the table is whole again.
    await row.click();
    await expect(page.locator('.inline-diff')).toHaveCount(0);
  });

  test('the name of a file opens its page, and Up comes back', async ({ page }) => {
    await page
      .locator('.work .file-row', { hasText: 'net.blk' })
      .getByRole('button', { name: /net\.blk/ })
      .click();

    const head = page.locator('.file-head-bar');
    await expect(head).toContainText('net: retry the read');
    await expect(head.getByLabel('File')).toHaveValue('src/net.blk');
    await expect(page.locator('.change-page')).toHaveCount(0);
    await expect(page.locator('.diff-slot .file-bar h2')).toContainText('net.blk');
    expect(page.url()).toContain('view=file');

    await head.getByRole('button', { name: 'Up' }).click();
    await expect(page.locator('.change-page')).toBeVisible();
    // The file stays open under its row, as on Gerrit.
    await expect(page.locator('.inline-diff .file-bar h2')).toContainText('net.blk');
  });

  test('the keys walk the files of the page, and u goes up', async ({ page }) => {
    // The first file, so the next one exists.
    await page.locator('.file-row .file-link').first().click();
    const picker = page.locator('.file-head-bar').getByLabel('File');
    const first = await picker.inputValue();

    await page.keyboard.press(']');
    await expect(picker).not.toHaveValue(first);
    await expect(page.locator('.file-head-bar')).toBeVisible();

    await page.keyboard.press('u');
    await expect(page.locator('.change-page')).toBeVisible();
  });

  test('Back leaves the page of a file for the change page', async ({ page }) => {
    await page
      .locator('.work .file-row', { hasText: 'net.blk' })
      .getByRole('button', { name: /net\.blk/ })
      .click();
    await expect(page.locator('.file-head-bar')).toBeVisible();

    await page.goBack();
    await expect(page.locator('.change-page')).toBeVisible();
    await expect(page.locator('.file-head-bar')).toHaveCount(0);
  });

  test('a remark in the Comments tab opens the page of its file', async ({ page }) => {
    await page.getByRole('tab', { name: /^Comments/ }).click();
    await expect(page.getByText('No comments yet.')).toBeVisible();

    await page.getByRole('tab', { name: 'Files' }).click();
    const row = page.locator('.work .file-row', { hasText: 'net.blk' });
    await row.click();
    await page.locator('.inline-diff td.gutter-comment').first().click();
    await page.getByRole('textbox').first().fill('Down here.');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(card(page, 'Down here.')).toBeVisible();
    await row.click();
    await expect(page.locator('.inline-diff')).toHaveCount(0);

    await page.getByRole('tab', { name: /^Comments/ }).click();
    await page.locator('.comment-row', { hasText: 'Down here.' }).click();

    await expect(page.locator('.file-head-bar')).toBeVisible();
    await expect(
      page.locator('.diff-slot').getByRole('article').filter({ hasText: 'Down here.' }),
    ).toBeVisible();
  });
});

test('a change with one version still shows the patch set bar, to copy its hash', async ({
  page,
}) => {
  server = await start({ config: { ui: { layout: 'gerrit-like' } } });
  await page.goto(server.url);
  await openChange(page, /long: touch two places far apart/);

  const bar = page.locator('.patch-bar');
  await expect(bar.locator('#read-set option')).toHaveCount(1);
  await expect(bar.getByRole('button', { name: 'Copy the commit hash' })).toBeVisible();

  // The page of a file has a bar of its own.
  await page.locator('.file-row', { hasText: 'long.c' }).locator('.file-link').click();
  await expect(page.locator('.file-head-bar')).toBeVisible();
  await expect(bar.getByRole('button', { name: 'Copy the commit hash' })).toBeVisible();
});

test('the layout is picked in the preferences, and kept', async ({ page }) => {
  server = await start();
  await page.goto(server.url);
  await expect(page.locator('.side')).toBeVisible();

  await page.getByRole('button', { name: '⚙' }).click();
  await page.getByRole('dialog').getByLabel('Layout').selectOption('gerrit-like');
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  await expect(page.locator('.change-page')).toBeVisible();
  await expect(page.locator('.side')).toHaveCount(0);

  await page.reload();
  await expect(page.locator('.change-page')).toBeVisible();

  const stored = readFileSync(join(server.fixture.config, 'qreview', 'config.json'), 'utf8');
  expect(JSON.parse(stored).ui.layout).toBe('gerrit-like');
});

test.describe('the Comments tab, over REST', () => {
  test.beforeEach(async ({ page }) => {
    server = await start({ gerrit: true, config: { ui: { layout: 'gerrit-like' } } });
    writeFileSync(
      join(server.fixture.bin!, 'comments.json'),
      `)]}'\n${JSON.stringify(GERRIT_THREADS)}\n`,
    );
    await page.goto(server.url);
    await openChange(page, /net: retry the read/);
  });

  test('lists every thread of Gerrit, the unresolved ones first', async ({ page }) => {
    await page.getByRole('tab', { name: /^Comments/ }).click();
    const tab = page.locator('.comments-tab');

    // Unresolved: ask1 and its reply are one thread, old1 and mine1 wait too.
    await expect(tab.getByRole('radio', { name: /Unresolved/ })).toBeChecked();
    await expect(tab.locator('.comment-row')).toHaveCount(3);
    await expect(tab).not.toContainText('Rename this function.');

    await tab.getByRole('radio', { name: /All/ }).check();
    await expect(tab.locator('.comment-row')).toHaveCount(4);
    await expect(tab.locator('.comment-row.is-resolved')).toContainText('Rename this function.');
  });
});

test('a remark on a file that Ignore whitespace hides leaves the reader on the change page', async ({
  page,
}) => {
  server = await start({
    config: { ui: { layout: 'gerrit-like' }, diff: { ignoreWhitespace: 'all' } },
  });
  await page.goto(server.url);

  // Write the remark past the page, which does not list the file.
  type Session = { series: { changes: { key: string; subject: string }[] } };
  const session = await page.request.get(new URL('/api/session', server.url).href);
  const { series } = (await session.json()) as Session;
  const { key } = series.changes.find((change) => change.subject.startsWith('long:'))!;
  const answer = await page.request.post(new URL(`/api/changes/${key}/comments`, server.url).href, {
    data: {
      scope: 'line',
      file: 'src/spacing.c',
      side: 'new',
      startLine: 2,
      endLine: 2,
      body: 'On the spaces.',
    },
  });
  expect(answer.ok()).toBe(true);
  await page.reload();
  await openChange(page, /long: touch two places far apart/);

  await page.getByRole('tab', { name: /^Comments/ }).click();
  await page.locator('.comment-row', { hasText: 'On the spaces.' }).click();

  await expect(page.locator('p.error')).toContainText('is not in the list of files');
  await expect(page.locator('.change-page')).toBeVisible();
  await expect(page.locator('.file-head-bar')).toHaveCount(0);
});
