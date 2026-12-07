// An image of the change, drawn: the old and the new version, with their
// size, in the classic and the Gerrit-like layouts.

import { expect, test, type Locator, type Page } from '@playwright/test';
import { openChange, openFile } from './act.ts';
import { start, type Running } from './server.ts';

let server: Running;

test.afterEach(() => server?.stop());

/// The figures of the image on the screen, by side.
function figures(scope: Page | Locator) {
  return {
    old: scope.locator('.image-view figure[data-side="old"]'),
    new: scope.locator('.image-view figure[data-side="new"]'),
  };
}

async function drawn(figure: Locator, facts: string) {
  await expect(figure.locator('img')).toBeVisible();
  await expect(figure.locator('figcaption')).toContainText(facts);
}

test.describe('in the classic layout', () => {
  test.beforeEach(async ({ page }) => {
    server = await start({ images: true });
    await page.goto(server.url);
    await openChange(page, /docs: redraw the icons/);
  });

  test('an added image shows its new version', async ({ page }) => {
    await openFile(page, 'a.png');
    const { old, new: now } = figures(page);
    await drawn(now, '30 × 30 px');
    await expect(old).toHaveCount(0);
    await expect(page.getByText('A binary file has no diff to read.')).toHaveCount(0);
  });

  test('a changed image shows both versions, side by side', async ({ page }) => {
    await openFile(page, 'b.png');
    const { old, new: now } = figures(page);
    await drawn(old, '40 × 20 px');
    await drawn(now, '80 × 20 px');
    await expect(now.locator('figcaption')).toContainText(/\d[\d,]* bytes/);

    const [left, right] = await Promise.all([old.boundingBox(), now.boundingBox()]);
    expect(right!.x, 'the new version stands right of the old one').toBeGreaterThan(left!.x);
  });

  test('a deleted image shows its old version', async ({ page }) => {
    await openFile(page, 'gone.png');
    const { old, new: now } = figures(page);
    await drawn(old, '10 × 10 px');
    await expect(now).toHaveCount(0);
  });

  test('an image too large to serve says why', async ({ page }) => {
    await openFile(page, 'huge.png');
    await expect(figures(page).new).toContainText('larger than 16 MiB');
  });

  test('an SVG reads as text, and draws on request without its script', async ({ page }) => {
    await openFile(page, 'icon.svg');
    await expect(page.locator('table.code')).toBeVisible();
    await expect(page.locator('.image-view')).toHaveCount(0);

    await page.getByRole('button', { name: 'Show rendered' }).click();
    const pane = page.getByRole('complementary', { name: 'The image, drawn' });
    await drawn(figures(pane).old, '120 × 40 px');
    await drawn(figures(pane).new, '120 × 40 px');
    await expect(page.locator('table.code')).toBeVisible();
    expect(await page.title()).not.toBe('ran');
  });
});

test('an HTML page is drawn on request, without its script', async ({ page }) => {
  server = await start({ images: true });
  await page.goto(server.url);
  await openChange(page, /docs: redraw the icons/);
  await openFile(page, 'page.html');
  await expect(page.locator('table.code')).toBeVisible();

  // The browser announces a request before the policy blocks it, so what
  // counts is an answer.
  const far: string[] = [];
  const blocked: string[] = [];
  page.on('response', (response) => {
    if (!response.url().startsWith(server.url.split('/?')[0])) {
      far.push(response.url());
    }
  });
  page.on('requestfailed', (request) => blocked.push(request.failure()?.errorText ?? ''));
  await page.getByRole('button', { name: 'Show rendered' }).click();
  const pane = page.getByRole('complementary', { name: 'The page, drawn' });
  await expect(pane).toContainText('Drawn without scripts and without network');
  const frame = pane.frameLocator('iframe');
  await expect(frame.locator('h1')).toHaveText('The page');
  await expect(frame.locator('h1')).toHaveCSS('color', 'rgb(26, 115, 232)');
  await expect.poll(() => blocked).toContain('csp');
  expect(far, 'the page reaches no other host').toEqual([]);
});

test('a row of an image opens in the Gerrit-like layout', async ({ page }) => {
  server = await start({ images: true, config: { ui: { layout: 'gerrit-like' } } });
  await page.goto(server.url);
  await openChange(page, /docs: redraw the icons/);

  for (const [name, sides] of [
    ['a.png', ['new']],
    ['b.png', ['old', 'new']],
    ['gone.png', ['old']],
  ] as const) {
    const row = page.locator('.work .file-row', { hasText: name });
    await row.click();
    const diff = page.locator('.inline-diff');
    await expect(diff.locator('.file-bar h2')).toContainText(name);
    for (const side of ['old', 'new'] as const) {
      const figure = figures(diff)[side];
      if ((sides as readonly string[]).includes(side)) {
        await expect(figure.locator('img')).toBeVisible();
      } else {
        await expect(figure).toHaveCount(0);
      }
    }
    await row.click();
    await expect(diff).toHaveCount(0);
  }
});
