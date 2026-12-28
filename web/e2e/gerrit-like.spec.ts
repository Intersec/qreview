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
    // The cursor is on the row of the file, and no diff is open.
    await expect(page.locator('.work .file-row.is-cursor')).toContainText('net.blk');
    await expect(page.locator('.inline-diff')).toHaveCount(0);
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

  test('j and k walk the rows, o opens the page, and u comes back to the row', async ({ page }) => {
    const cursor = page.locator('.work .file-row.is-cursor');
    const picker = page.locator('.file-head-bar').getByLabel('File');
    const rows = page.locator('.work .file-row');
    await expect(rows.nth(1)).toBeVisible();

    // No row is picked yet, so there is no page to go to.
    await page.keyboard.press('o');
    await expect(page.locator('.change-page')).toBeVisible();

    await page.keyboard.press('j');
    await expect(rows.nth(0)).toHaveClass(/is-cursor/);
    await page.keyboard.press('j');
    await expect(rows.nth(1)).toHaveClass(/is-cursor/);
    await page.keyboard.press('k');
    await expect(rows.nth(0)).toHaveClass(/is-cursor/);
    await page.keyboard.press('j');
    await expect(cursor).toHaveCount(1);
    await expect(page.locator('.inline-diff')).toHaveCount(0);

    const path = await cursor.getAttribute('title');
    await page.keyboard.press('o');
    await expect(picker).toHaveValue(path!);

    // No diff stays open, so the next key walks the rows again.
    await page.keyboard.press('u');
    await expect(rows.nth(1)).toHaveClass(/is-cursor/);
    await expect(page.locator('.inline-diff')).toHaveCount(0);
    await page.keyboard.press('k');
    await expect(rows.nth(0)).toHaveClass(/is-cursor/);
  });

  test('i opens the diff under the row, and j walks its lines', async ({ page }) => {
    const rows = page.locator('.work .file-row');
    await expect(rows.nth(0)).toBeVisible();
    await page.keyboard.press('j');
    await page.keyboard.press('i');
    await expect(page.locator('.inline-diff .file-bar h2')).toBeVisible();

    await page.keyboard.press('j');
    await expect(page.locator('.inline-diff .row-cursor')).toHaveCount(1);
    await expect(rows.nth(0)).toHaveClass(/is-cursor/);

    await page.keyboard.press('i');
    await expect(page.locator('.inline-diff')).toHaveCount(0);
    await page.keyboard.press('j');
    await expect(rows.nth(1)).toHaveClass(/is-cursor/);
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
