// The review on a phone: one column that fits the screen, and every step of
// a review done with a finger. The viewport is the one of a phone, with
// touch events, and each tap is a tap.

import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { card, openChange } from './act.ts';
import { GERRIT_THREADS } from './fixture.ts';
import { start, type Running } from './server.ts';

test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

let server: Running;

test.afterEach(() => server?.stop());

async function serve(page: Page, layout: 'classic' | 'gerrit-like', diff?: string) {
  server = await start({ gerrit: true, config: { ui: { layout, ...(diff ? { diff } : {}) } } });
  writeFileSync(
    join(server.fixture.bin!, 'comments.json'),
    `)]}'\n${JSON.stringify(GERRIT_THREADS)}\n`,
  );
  await page.goto(server.url);
}

/// The page itself never scrolls sideways. Only a block of code may.
async function fits(page: Page) {
  const [scroll, width] = await page.evaluate(() => [
    document.documentElement.scrollWidth,
    window.innerWidth,
  ]);
  expect(scroll).toBe(width);
}

/// Open a change and one of its files from the drawer of the classic layout.
async function openInDrawer(page: Page, subject: RegExp, file: string) {
  const toggle = page.getByRole('button', { name: 'The series' });
  await toggle.tap();
  const drawer = page.locator('.side');
  await drawer.getByRole('button', { name: subject }).tap();
  await drawer.locator('.file-row', { hasText: file }).tap();
  await expect(page.locator('.file-bar h2')).toContainText(file);
  // The drawer stood over the diff, so it goes once the file is picked.
  await expect(drawer).toHaveCount(0);
}

function sent(): string {
  try {
    return readFileSync(join(server.fixture.bin!, 'curl.log'), 'utf8');
  } catch {
    return '';
  }
}

for (const width of [360, 390]) {
  test(`at ${width} px nothing scrolls the page sideways`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await serve(page, 'classic');
    await fits(page);
    await openInDrawer(page, /long: touch two places/, 'long.c');
    await fits(page);
    await page.getByRole('button', { name: 'The series' }).tap();
    await fits(page);
    server.stop();

    await serve(page, 'gerrit-like');
    await page
      .getByRole('button', { name: /net: retry the read/ })
      .first()
      .tap();
    await page.locator('.file-row').first().waitFor();
    await fits(page);
    await page.getByRole('button', { name: /net\.blk/ }).tap();
    await page.locator('.file-head-bar').waitFor();
    await fits(page);
  });
}

test('a review with a finger, in the classic layout', async ({ page }) => {
  await serve(page, 'classic');
  await openInDrawer(page, /net: retry the read/, 'net.blk');

  // A remark starts with a tap on a line number.
  await page.locator('td.gutter-comment[data-column="new"]').first().tap();
  await page.getByRole('textbox').first().fill('Name this after what it does.');
  await page.locator('form.talk-box').getByLabel('For Gerrit').tap();
  await page.getByRole('button', { name: 'Save', exact: true }).tap();
  await expect(card(page, 'Name this after what it does.')).toBeVisible();

  // A reply to a thread of Gerrit, and a thread marked Done.
  const loop = page.locator('.posted-box', { hasText: 'Where does this loop stop?' });
  await loop.getByRole('button', { name: 'Reply' }).tap();
  await loop.getByRole('textbox').fill('It stops after three tries.');
  await loop.getByRole('button', { name: 'Save', exact: true }).tap();
  await expect(loop.locator('.talk-reply').last()).toContainText('It stops after three tries.');
  await loop.getByLabel('Done').tap();
  await expect(loop).toHaveClass(/talk-done/);

  // Send, with a button: a phone has no Enter to press.
  await page.getByRole('button', { name: /^Send to Gerrit/ }).tap();
  const dialog = page.getByRole('dialog', { name: 'Send this change to Gerrit' });
  const box = (await dialog.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(390);
  await dialog.getByRole('button', { name: 'Send', exact: true }).tap();
  await expect(dialog).toHaveCount(0);
  expect(sent()).toContain('Name this after what it does.');
  await fits(page);
});

test('a review with a finger, in the Gerrit-like layout', async ({ page }) => {
  await serve(page, 'gerrit-like');
  await page
    .getByRole('button', { name: /net: retry the read/ })
    .first()
    .tap();
  await page.getByRole('button', { name: /net\.blk/ }).tap();
  await page.locator('.file-head-bar').waitFor();

  await page.locator('td.gutter-comment[data-column="new"]').first().tap();
  await page.getByRole('textbox').first().fill('Is this the only exit?');
  await page.locator('form.talk-box').getByLabel('For Gerrit').tap();
  await page.getByRole('button', { name: 'Save', exact: true }).tap();
  await expect(card(page, 'Is this the only exit?')).toBeVisible();

  const loop = page.locator('.posted-box', { hasText: 'Where does this loop stop?' });
  await loop.getByRole('button', { name: 'Reply' }).tap();
  await loop.getByRole('textbox').fill('After three tries.');
  await loop.getByRole('button', { name: 'Save', exact: true }).tap();
  await loop.getByLabel('Done').tap();
  await expect(loop).toHaveClass(/talk-done/);

  await page.getByRole('button', { name: /^Send to Gerrit/ }).tap();
  const dialog = page.getByRole('dialog', { name: 'Send this change to Gerrit' });
  await dialog.getByRole('button', { name: 'Send', exact: true }).tap();
  await expect(dialog).toHaveCount(0);
  expect(sent()).toContain('Is this the only exit?');

  // Up to the change, where the file table fits the screen.
  await page.getByRole('button', { name: 'Up' }).tap();
  await page.locator('.file-row').first().waitFor();
  await fits(page);
});

test('the diff opens unified on a phone, and the preference stays', async ({ page }) => {
  await serve(page, 'classic', 'side-by-side');
  await openInDrawer(page, /long: touch two places/, 'long.c');

  const toggle = page.getByRole('button', { name: /^(Unified|Side by side)$/ });
  await expect(toggle).toHaveText('Side by side');
  await toggle.tap();
  await expect(toggle).toHaveText('Unified');

  // Wide again, the saved preference is the side by side view.
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.reload();
  await expect(page.getByRole('button', { name: /^(Unified|Side by side)$/ })).toHaveText(
    'Unified',
  );
});

test('the buttons of the top bar wait in a menu', async ({ page }) => {
  await serve(page, 'gerrit-like');
  await page
    .getByRole('button', { name: /net: retry the read/ })
    .first()
    .waitFor();

  const more = page.getByRole('button', { name: 'More actions' });
  await expect(page.getByRole('button', { name: /^Copy the series/ })).toBeHidden();
  await more.tap();
  await page.getByRole('button', { name: /Preferences/ }).tap();
  const prefs = page.getByRole('dialog', { name: 'Preferences' });
  const box = (await prefs.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(390);
  await prefs.getByRole('button', { name: 'Cancel' }).tap();

  // Wide enough, the menu goes and its buttons stand in the bar.
  await page.setViewportSize({ width: 1600, height: 900 });
  await expect(more).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Copy the series/ })).toBeVisible();
});

for (const layout of ['classic', 'gerrit-like'] as const) {
  test(`the button that copies the hash fits a finger, in the ${layout} layout`, async ({
    page,
  }) => {
    await serve(page, layout);
    // The change on Gerrit has two versions, so its bar always shows.
    if (layout === 'classic') {
      await openInDrawer(page, /net: retry the read/, 'net.blk');
    } else {
      await openChange(page, /net: retry the read/);
    }

    const button = page.getByRole('button', { name: 'Copy the commit hash' });
    await button.waitFor();
    const box = (await button.boundingBox())!;
    expect(box.width).toBeGreaterThanOrEqual(44);
    expect(box.height).toBeGreaterThanOrEqual(44);
  });
}
