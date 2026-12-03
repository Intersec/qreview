// The agent that qreview starts, in the pane on the right.
//
// The agent is a shell script, not a real agent: it prints, reads a line,
// and answers, which is all a terminal has to carry.

import { expect, test, type Page } from '@playwright/test';
import { start, type Running } from './server.ts';

const FAKE = [
  'sh',
  '-c',
  'printf "fake agent ready\\n"; read line; printf "you said: %s\\n" "$line"; exec sleep 100',
];

let server: Running;

test.afterEach(() => server?.stop());

async function open(page: Page, config: object) {
  server = await start({ config });
  await page.goto(server.url);
  await expect(page.getByRole('button', { name: /long: touch two places/ })).toBeVisible();
}

const pane = (page: Page) => page.getByRole('complementary', { name: 'The agent' });
const screen = (page: Page) => pane(page).locator('.xterm-rows');
const agentButton = (page: Page) => page.getByRole('button', { name: 'Agent', exact: true });

test('without agent.command, the page has no pane', async ({ page }) => {
  await open(page, {});

  await expect(agentButton(page)).toHaveCount(0);
  await expect(pane(page)).toHaveCount(0);
});

test('the reader starts the agent, types into it, and stops it', async ({ page }) => {
  await open(page, { agent: { command: FAKE } });

  await agentButton(page).click();
  await expect(pane(page).getByRole('status')).toHaveText('Not started');
  await pane(page).getByRole('button', { name: 'Start' }).click();

  await expect(pane(page).getByRole('status')).toHaveText('Running');
  await expect(screen(page)).toContainText('fake agent ready');
  // Start puts the keyboard in the terminal: j is a letter here, not a move.
  await page.keyboard.type('just a line');
  await page.keyboard.press('Enter');
  await expect(screen(page)).toContainText('you said: just a line');

  await pane(page).getByRole('button', { name: 'Stop' }).click();
  await expect(pane(page).getByRole('status')).toHaveText(/Stopped/);
});

test('a reload draws the screen again, and the agent goes on', async ({ page }) => {
  await open(page, { agent: { command: FAKE, autostart: true } });
  await agentButton(page).click();
  await expect(screen(page)).toContainText('fake agent ready');

  await page.reload();

  await expect(pane(page).getByRole('status')).toHaveText('Running');
  await expect(screen(page)).toContainText('fake agent ready');
});

test('a click moves the keys between the terminal and the review', async ({ page }) => {
  await open(page, { agent: { command: FAKE, autostart: true } });

  await agentButton(page).click();
  await expect(screen(page)).toContainText('fake agent ready');
  await pane(page).locator('.xterm-screen').click();
  // In the terminal, ? is a letter for the agent, not the help of the review.
  await page.keyboard.type('first?');
  await page.keyboard.press('Enter');
  await expect(screen(page)).toContainText('you said: first?');
  await expect(page.getByRole('dialog')).toHaveCount(0);

  // A click on the review gives the keys back: ? opens its help.
  await page.getByRole('button', { name: /long: touch two places/ }).click();
  await page.keyboard.press('?');
  await expect(page.getByRole('dialog')).toBeVisible();
});

test('a command that is not there says why', async ({ page }) => {
  await open(page, { agent: { command: ['qreview-no-such-agent'] } });

  await agentButton(page).click();
  await pane(page).getByRole('button', { name: 'Start' }).click();

  await expect(pane(page).getByRole('status')).toHaveText('Failed to start');
  await expect(pane(page).getByRole('alert')).toContainText('qreview-no-such-agent');
});
