// The buttons of the top bar go into a menu once they no longer fit on its
// line, at any width of the window, and come back when they fit again.

import { expect, test } from '@playwright/test';
import { start, type Running } from './server.ts';

let server: Running;

test.beforeEach(async ({ page }) => {
  server = await start({ gerrit: true });
  await page.setViewportSize({ width: 700, height: 800 });
  await page.goto(server.url);
  // Not the series: on a narrow window it is a closed drawer.
  await page.locator('.change-bar').waitFor();
});

test.afterEach(() => server?.stop());

test('the buttons wait in a menu while the bar is too narrow', async ({ page }) => {
  const more = page.getByRole('button', { name: 'More actions' });
  const copy = page.getByRole('button', { name: /^Copy the series/ });
  await expect(copy).toBeHidden();

  await more.click();
  await expect(more).toHaveAttribute('aria-expanded', 'true');
  await expect(copy).toBeVisible();
  // A button of the menu does its work, and the menu closes.
  await page.getByRole('button', { name: /Preferences/ }).click();
  await expect(page.getByRole('dialog', { name: 'Preferences' })).toBeVisible();
  await expect(copy).toBeHidden();
  await page.getByRole('button', { name: 'Cancel' }).click();

  // A click outside closes it too.
  await more.click();
  await page.locator('main').click({ position: { x: 10, y: 10 } });
  await expect(copy).toBeHidden();

  await page.setViewportSize({ width: 1600, height: 900 });
  await expect(more).toHaveCount(0);
  await expect(copy).toBeVisible();
});

test('the bar does not change while its buttons fit', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await expect(page.getByRole('button', { name: 'More actions' })).toHaveCount(0);
  // The order stays the one from before the menu: Fix, then Copy, then ⚙.
  const names = await page.locator('.bar-actions .chip:visible').allTextContents();
  const at = (word: string) => names.findIndex((n) => n.includes(word));
  expect(at('Fix this change')).toBeLessThan(at('Clean'));
  expect(at('Copy the series')).toBeLessThan(at('⚙'));
});
