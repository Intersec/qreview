// Screenshots of the interface, for a person or an agent to look at.
//
// `npm run shots` writes them under e2e/.shots. They are not a test: nothing
// passes or fails here, it only makes the interface visible.

import { chromium, expect, type Page } from '@playwright/test';
import { mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import config from '../playwright.config.ts';
import { openChange, openFile, pickTheme, useSplit } from './act.ts';
import { build, rebaseNewest, GERRIT_THREADS } from './fixture.ts';
import { start } from './server.ts';

const OUT = join(import.meta.dirname, '.shots');

async function openLongFile(page: Page) {
  await openChange(page, /long: touch two places/);
  await openFile(page, 'long.c');
}

/// Wait for the end of each animation on the page, so a shot never
/// catches a box that unfolds.
async function settled(page: Page) {
  await page.evaluate(() =>
    Promise.allSettled(
      document
        .getAnimations()
        // A spinner never ends, and a cancelled animation rejects.
        .filter((animation) => animation.effect?.getComputedTiming().endTime !== Infinity)
        .map((animation) => animation.finished),
    ),
  );
}

const server = await start({ markdown: true });
// A second repository, with work that is not committed and a Gerrit that
// already holds remarks. Both put things on the screen the first one cannot.
const other = await start({ dirty: true, gerrit: true });
// A third one, where the newest change has a second version on a new base.
const moved = build();
moved.previous = rebaseNewest(moved);
const rebased = await start({ on: moved, prev: true });
// A fourth one, for the themes that the binary carries.
const BUNDLED = join(import.meta.dirname, '..', '..', 'crates', 'qreview', 'themes');
const bundled = readdirSync(BUNDLED)
  .filter((file) => file.endsWith('.css'))
  .map((file) => file.slice(0, -'.css'.length))
  .sort();
const themed = await start({ config: { ui: { theme: 'night' } } });
// A fifth one, in the layout of the change page of Gerrit.
const gerritLike = await start({ gerrit: true, config: { ui: { layout: 'gerrit-like' } } });
// Its Comments tab lists the threads of Gerrit, which REST gives.
writeFileSync(
  join(gerritLike.fixture.bin!, 'comments.json'),
  `)]}'\n${JSON.stringify(GERRIT_THREADS)}\n`,
);
// A sixth one, whose newest change adds, changes and deletes images.
const pictured = await start({ images: true });
// A seventh one, with an agent in the pane. A script plays it: it prints
// what a terminal agent prints, colors included, and waits.
const FAKE_AGENT = [
  "printf '\\033[1;38;5;208m✻ A fake agent\\033[0m  \\033[90mstarted by qreview in its pane\\033[0m\\n\\n'",
  "printf '\\033[32m●\\033[0m Read \\033[1msrc/long.c\\033[0m\\n  \\033[90m⎿  412 lines\\033[0m\\n\\n'",
  "printf '\\033[32m●\\033[0m The loop never ends: \\033[31m- while (1)\\033[0m \\033[32m+ while (tries--)\\033[0m\\n\\n'",
  "printf '\\033[1m>\\033[0m '",
  'exec sleep 600',
].join('; ');
const agentic = await start({
  config: { agent: { command: ['sh', '-c', FAKE_AGENT], autostart: true } },
});
mkdirSync(OUT, { recursive: true });

const browser = await chromium.launch({
  executablePath: config.use?.launchOptions?.executablePath,
  args: ['--no-sandbox', '--disable-dev-shm-usage'],
});

for (const scheme of ['light', 'dark'] as const) {
  const page = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
    colorScheme: scheme,
  });
  const complaints: string[] = [];
  page.on('response', (response) => {
    if (response.status() >= 400) {
      complaints.push(`${response.status()} ${response.url()}`);
    }
  });
  page.on('console', (message) => {
    if (message.type() === 'error' || message.type() === 'warning') {
      complaints.push(`${message.type()}: ${message.text()}`);
    }
  });

  await page.goto(server.url);

  // The commit message, which is the file a change opens on.
  await openChange(page, /net: retry the read/);
  await openFile(page, 'Commit message');
  await page.screenshot({ path: join(OUT, `${scheme}-message.png`) });

  await openLongFile(page);
  await page.screenshot({ path: join(OUT, `${scheme}-unified.png`) });

  // The context between the two hunks, opened.
  await page
    .getByRole('button', { name: /common lines/ })
    .first()
    .click();
  await page.waitForTimeout(300);
  await page.screenshot({ path: join(OUT, `${scheme}-expanded.png`) });

  await useSplit(page);
  await page.screenshot({ path: join(OUT, `${scheme}-split.png`) });

  // A tab and spaces at the end of an added line, marked as Gerrit marks them.
  await openFile(page, 'spacing.c');
  await page.screenshot({ path: join(OUT, `${scheme}-whitespace.png`) });

  // A file too long to paint: the gap opened puts thousands of rows on the
  // screen, so the colors go and the bar says why.
  await openChange(page, /docs: rename the document/);
  await openFile(page, 'huge.c');
  await page
    .getByRole('button', { name: /common lines/ })
    .first()
    .click();
  await page.waitForTimeout(300);
  await page.screenshot({ path: join(OUT, `${scheme}-plain.png`) });

  // A remark on the left side, on the line the change deletes. It sits under
  // the left column, because that is the side it speaks of.
  await page
    .locator('tr', { has: page.locator('td.gutter[data-column="old"]:text-is("3")') })
    .locator('td.gutter-comment[data-column="old"]')
    .click();
  const left = page.getByRole('textbox').first();
  await left.waitFor();
  await left.fill('This line was doing something.');
  await page.screenshot({ path: join(OUT, `${scheme}-leftside.png`) });
  await page.getByRole('button', { name: 'Cancel' }).click();

  // A Markdown file, with its rendered page beside the diff and the blocks
  // the change touches marked in the margin.
  await openChange(page, /docs: rework the guide/);
  await openFile(page, 'guide.md');
  await page.getByRole('button', { name: 'Show rendered' }).click();
  await page.locator('.md-doc [data-lines]').first().waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-rendered.png`) });

  await page.getByRole('button', { name: 'Hide rendered' }).click();

  // An AsciiDoc file, in the same pane.
  await openChange(page, /docs: write a manual/);
  await openFile(page, 'manual.adoc');
  await page.getByRole('button', { name: 'Show rendered' }).click();
  await page.locator('.md-doc [data-lines]').first().waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-asciidoc.png`) });
  await page.getByRole('button', { name: 'Hide rendered' }).click();

  // A Mermaid diagram, drawn in its frame, near the end of the guide.
  await openChange(page, /docs: write a guide/);
  await openFile(page, 'guide.md');
  await page.getByRole('button', { name: 'Show rendered' }).click();
  const frame = page.locator('.md-diagram iframe');
  await frame.waitFor();
  await page.waitForFunction(
    () => (document.querySelector('.md-diagram iframe')?.getBoundingClientRect().height ?? 0) > 20,
  );
  await frame.evaluate((el) => el.scrollIntoView({ block: 'center' }));
  await page.screenshot({ path: join(OUT, `${scheme}-mermaid.png`) });

  // The rendered pane dragged wide, to read the document more than the diff.
  // The last shot with the pane, so the width it keeps changes no other one.
  const split = page.locator('.rendered-split');
  const at = (await split.boundingBox())!;
  await page.mouse.move(at.x + 3, at.y + 40);
  await page.mouse.down();
  await page.mouse.move(at.x - 500, at.y + 40, { steps: 6 });
  await page.mouse.up();
  await page.screenshot({ path: join(OUT, `${scheme}-rendered-wide.png`) });
  await page.getByRole('button', { name: 'Hide rendered' }).click();

  // An image the change redrew: the old and the new version, side by side.
  {
    const drawn = await browser.newPage({
      viewport: { width: 1600, height: 1000 },
      colorScheme: scheme,
    });
    await drawn.goto(pictured.url);
    await openChange(drawn, /docs: redraw the icons/);
    await openFile(drawn, 'b.png');
    await drawn.locator('.image-view figure[data-side="new"] img').waitFor();
    await drawn.screenshot({ path: join(OUT, `${scheme}-image.png`) });
    // An SVG, drawn beside its text diff.
    await openFile(drawn, 'icon.svg');
    await drawn.getByRole('button', { name: 'Show rendered' }).click();
    await drawn.locator('.rendered-pane figure[data-side="new"] img').waitFor();
    await drawn.screenshot({ path: join(OUT, `${scheme}-image-svg.png`) });
    // An HTML page, drawn in its frame beside its diff.
    await drawn.getByRole('button', { name: 'Hide rendered' }).click();
    await openFile(drawn, 'page.html');
    await drawn.getByRole('button', { name: 'Show rendered' }).click();
    await drawn.frameLocator('.page-pane iframe').locator('h1').waitFor();
    await drawn.screenshot({ path: join(OUT, `${scheme}-page.png`) });
    await drawn.close();
  }

  // The panel, which is where the settings live now.
  await page.getByRole('button', { name: '⚙' }).click();
  await page.screenshot({ path: join(OUT, `${scheme}-preferences.png`) });
  await page.getByRole('button', { name: 'Cancel' }).click();

  // The list of keys, which grows with each key taken from Gerrit.
  await page.keyboard.press('?');
  await page.getByRole('dialog', { name: 'Keyboard shortcuts' }).waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-keys.png`) });
  await page.keyboard.press('Escape');

  // The whole Change-Id in the bar, and the file filter under the keyboard.
  await openChange(page, /long: touch two places/);
  await page.keyboard.press('/');
  await page.screenshot({ path: join(OUT, `${scheme}-filter.png`) });

  // A merge, read against the auto-merge, with each parent one line down
  // the base selector.
  await openChange(page, /Merge branch side into main/);
  await openFile(page, 'net.blk');
  await page.screenshot({ path: join(OUT, `${scheme}-merge.png`) });
  // The light theme chosen on a dark system: a `dark:` class would follow
  // the system and show here.
  if (scheme === 'dark') {
    await page.evaluate(() => (document.documentElement.dataset.theme = 'light'));
    await page.screenshot({ path: join(OUT, 'light-on-dark-merge.png') });
    await page.evaluate(() => delete document.documentElement.dataset.theme);
  }

  // The blame of the left side, and the tooltip of a line that the merge
  // under the series wrote.
  await openChange(page, /net: retry the read/);
  await openFile(page, 'net.blk');
  await page.keyboard.press('b');
  await page
    .locator('tr', { has: page.locator('td.gutter[data-column="old"]:text-is("3")') })
    .locator('td.blame')
    .hover();
  await page.getByRole('tooltip').waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-blame.png`) });
  await page.keyboard.press('b');

  // The blame while the older lines are on their way: the lines of the
  // series first, held here until the shot is taken.
  const whole = /\/blame\?(?!.*part=recent)/;
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route(whole, async (route) => {
    await held;
    await route.continue();
  });
  await page.locator('.file-bar h2').hover();
  await page.keyboard.press('b');
  await page.getByRole('button', { name: 'Loading blame…' }).waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-blame-loading.png`) });
  release();
  await page.locator('td.blame .blame-wait').first().waitFor({ state: 'detached' });
  await page.unroute(whole);
  await page.keyboard.press('b');

  // A range picked with the keyboard, and the comment it offers.
  await openChange(page, /long: touch two places/);
  await openFile(page, 'long.c');
  for (const key of ['j', 'j', 'v', 'j', 'j', 'j']) {
    await page.keyboard.press(key);
  }
  await page.keyboard.press('c');
  await page.getByRole('textbox').first().fill('These four lines say one thing.');
  await page.screenshot({ path: join(OUT, `${scheme}-range.png`) });
  await page.getByRole('button', { name: 'Cancel' }).click();

  // A comment, open on its line.
  await openChange(page, /net: retry the read/);
  await openFile(page, 'net.blk');
  await page.locator('td.gutter-comment[data-column="new"]').nth(2).click();
  await page.getByRole('textbox').first().fill('This loop never ends when the socket closes.');
  await page.screenshot({ path: join(OUT, `${scheme}-comment.png`) });

  // The list of what the session holds, with a remark in two changes. The
  // two themes share one server, so the second pass finds the remarks of
  // the first: the wait is on a count of rows, never on a total.
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.locator('.list-row').first().waitFor();

  await openChange(page, /long: touch two places/);
  await openFile(page, 'long.c');
  await page.locator('td.gutter-comment[data-column="new"]').nth(3).click();
  const box = page.getByRole('textbox').first();
  await box.waitFor();
  await box.fill('This line is the one to read twice.');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.locator('.list-row').nth(1).waitFor();
  await page.screenshot({ path: join(OUT, `${scheme}-comment-list.png`) });

  // A conversation with the agent, written the way the agent writes it:
  // through the API, with the page told by the events route. A question
  // that waits for the reader, and a remark of the agent marked done.
  const api = (path: string) => new URL(path, server.url).href;
  const written = (await (await page.request.get(api('/api/comments'))).json()) as {
    key: string;
    subject: string;
    comments: {
      id: string;
      parent: string | null;
      body: string;
      anchor: { file: string; startLine: number | null } | null;
    }[];
  }[];
  const long = written.find((change) => change.subject.startsWith('long:'));
  const remark = long?.comments.find(
    (c) => c.parent === null && c.body.startsWith('This line is the one'),
  );
  if (long && remark) {
    // A wait of the agent, so the server counts one as listening and the
    // writes below tell the page so. A number the server never gave answers
    // at once.
    await page.request.get(api('/api/events?after=999999999&who=agent'));
    const comments = api(`/api/changes/${long.key}/comments`);
    await page.request.post(comments, {
      data: {
        scope: 'line',
        parent: remark.id,
        author: 'agent',
        blocked: true,
        body: 'Twice because it locks, or because it reads? I need to know before I split it.',
      },
    });
    const own = await page.request.post(comments, {
      data: {
        scope: 'line',
        // The place of the remark above, which the diff is known to show.
        file: remark.anchor?.file,
        side: 'new',
        startLine: remark.anchor?.startLine ?? 1,
        author: 'agent',
        body: 'The name of this function no longer says what it does.',
      },
    });
    if (!own.ok()) {
      complaints.push(`agent remark: ${own.status()} ${await own.text()}`);
    }
    const { id } = (await own.json()) as { id: string };
    const done = await page.request.patch(`${comments}/${id}`, {
      data: { done: true, author: 'agent' },
    });
    if (!done.ok()) {
      complaints.push(`done: ${done.status()} ${await done.text()}`);
    }
    await page.locator('.talk-blocked').first().waitFor();
    // Said rather than thrown, so the cards on the page are in the report
    // and the shots after this one are still taken.
    const folded = await page
      .locator('.talk-folded')
      .first()
      .waitFor({ timeout: 5000 })
      .then(() => true)
      .catch(() => false);
    if (!folded) {
      const cards = await page
        .locator('article.talk-box')
        .evaluateAll((all) =>
          all.map((card) => `${card.className} | ${card.textContent?.slice(0, 80) ?? ''}`),
        );
      complaints.push(`no folded thread. The cards:\n    ${cards.join('\n    ')}`);
    }
    await page.screenshot({ path: join(OUT, `${scheme}-thread.png`) });

    // The dialog of Fix. The agent waits for an answer here, so it lists
    // that thread and offers to go there rather than to send.
    await page.keyboard.press('a');
    const dialog = page.getByRole('dialog', { name: 'Fix this change' });
    if (await dialog.isVisible({ timeout: 5000 }).catch(() => false)) {
      await page.screenshot({ path: join(OUT, `${scheme}-fix.png`) });
      await page.keyboard.press('Escape');
    } else {
      complaints.push('the dialog of Fix did not open');
    }

    // The same dialog on the series, which heads each change with its subject.
    await page.keyboard.press('A');
    const series = page.getByRole('dialog', { name: 'Fix the series' });
    if (await series.isVisible({ timeout: 5000 }).catch(() => false)) {
      await page.screenshot({ path: join(OUT, `${scheme}-fix-series.png`) });
      await page.keyboard.press('Escape');
    } else {
      complaints.push('the dialog of Fix the series did not open');
    }

    // The dialog that asks before Clean. The agent marked its remark done,
    // so Clean has a thread to list.
    await page.getByRole('button', { name: /^Clean/ }).click();
    const clean = page.getByRole('dialog', { name: 'Clean this change' });
    if (await clean.isVisible({ timeout: 5000 }).catch(() => false)) {
      await page.screenshot({ path: join(OUT, `${scheme}-clean.png`) });
      await page.keyboard.press('Escape');
    } else {
      complaints.push('the dialog of Clean did not open');
    }
  } else {
    complaints.push('no remark to start a conversation on');
  }

  if (complaints.length) {
    console.log(`${scheme}: the page complained\n  ${complaints.join('\n  ')}`);
  }
  await page.close();

  const second = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
    colorScheme: scheme,
  });

  // The work that is not committed, at the top of the series.
  await second.goto(other.url);
  await openChange(second, /Uncommitted changes/);
  await openFile(second, 'long.c');
  await second.screenshot({ path: join(OUT, `${scheme}-worktree.png`) });

  // The remarks Gerrit already holds, read only, beside one of your own.
  await openChange(second, /net: retry the read/);
  await openFile(second, 'net.blk');
  await second.locator('td.gutter-comment[data-column="new"]').first().click();
  const mine = second.getByRole('textbox').first();
  await mine.waitFor();
  await mine.fill('And the name of this function says nothing.');
  await second.getByRole('button', { name: 'Save', exact: true }).click();
  await second.locator('.talk-box:not(.posted-box)').first().waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-posted.png`) });

  // A remark staged for Gerrit: the box that stages it, then its card.
  await second.locator('td.gutter-comment[data-column="new"]').nth(3).click();
  await second.getByRole('textbox').first().fill('Please say why the loop stops at three.');
  await second.locator('form.talk-box').getByLabel('For Gerrit').check();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-box.png`) });
  await second.getByRole('button', { name: 'Save', exact: true }).click();
  await second.locator('.talk-tag-gerrit').first().waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-staged.png`) });

  // The dialog of Send, then the remark once it is a draft on Gerrit.
  await second.getByRole('button', { name: /^Send to Gerrit/ }).click();
  await second.getByRole('dialog').waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-send.png`) });
  await second.keyboard.press('Enter');
  await second.getByRole('dialog').waitFor({ state: 'detached' });
  await second.getByText('draft on Gerrit').first().waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-sent.png`) });

  // A line of the blame that opens its change on Gerrit.
  await second.keyboard.press('b');
  await second.locator('td.blame a[target="_blank"]').first().hover();
  await second.getByRole('tooltip').waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-blame-gerrit.png`) });
  await second.keyboard.press('b');

  // A remark Gerrit holds about the whole change, above the message.
  await openFile(second, 'Commit message');
  await second.locator('.posted-box').first().waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-posted-change.png`) });

  // The threads of Gerrit over REST: replies under their remark, and a
  // resolved thread folded. The file goes once the shot is taken, so the
  // next scheme reads the ssh answer again.
  const threads = join(other.fixture.bin!, 'comments.json');
  writeFileSync(threads, `)]}'\n${JSON.stringify(GERRIT_THREADS)}\n`);
  await second.getByRole('button', { name: 'Read the repository again' }).click();
  await openFile(second, 'net.blk');
  // The scheme before resolved this thread with its reply: open it again.
  const asking = second.locator('.posted-box', { hasText: 'Where does this loop stop?' });
  await asking.waitFor();
  if (await asking.evaluate((card) => card.classList.contains('talk-folded'))) {
    await asking.getByRole('button', { name: /Jane Reviewer/ }).click();
  }
  await second.getByText('At the first error.').waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-threads.png`) });

  // A reply in a thread of Gerrit, For Gerrit, that resolves it.
  await asking.getByRole('button', { name: 'Reply' }).click();
  await asking.getByRole('textbox').fill('It stops after three tries now.');
  await asking.getByLabel('For Gerrit').check();
  await asking.getByLabel('Resolve').check();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-reply-box.png`) });
  await asking.getByRole('button', { name: 'Save', exact: true }).click();
  await asking.locator('form').waitFor({ state: 'detached' });
  await second.waitForTimeout(300);
  if (await asking.evaluate((card) => card.classList.contains('talk-folded'))) {
    await asking.getByRole('button', { name: /Jane Reviewer/ }).click();
  }
  await asking.getByText('It stops after three tries now.').first().waitFor();
  await second.screenshot({ path: join(OUT, `${scheme}-gerrit-reply.png`) });
  await second.getByRole('button', { name: /^Send to Gerrit/ }).click();
  await second.getByRole('dialog').waitFor();
  await second.keyboard.press('Enter');
  await second.getByRole('dialog').waitFor({ state: 'detached' });
  rmSync(threads);
  await second.getByRole('button', { name: 'Read the repository again' }).click();

  // The work of the agent, named in the top bar.
  const otherSession = (await (
    await second.request.get(new URL('/api/session', other.url).href)
  ).json()) as { series: { changes: { key: string; subject: string }[] } };
  const net = otherSession.series.changes.find((c) => c.subject.startsWith('net:'));
  await second.route('**/api/events**', async (route) => {
    const answer = await route.fetch({ timeout: 0 });
    const task = { kind: 'fix', key: net?.key ?? '', id: null };
    await route.fulfill({
      response: answer,
      json: { ...(await answer.json()), agent: true, working: true, task },
    });
  });
  await second.reload();
  await second.getByRole('status').filter({ hasText: 'Agent fixing' }).waitFor({ timeout: 40_000 });
  await second.screenshot({ path: join(OUT, `${scheme}-agent-task.png`) });
  await second.unrouteAll({ behavior: 'ignoreErrors' });

  // The mark of an agent that listens, in the top bar.
  await second.route('**/api/events**', async (route) => {
    const answer = await route.fetch({ timeout: 0 });
    await route.fulfill({ response: answer, json: { ...(await answer.json()), agent: true } });
  });
  await second.reload();
  await second.locator('.agent-on').waitFor({ timeout: 40_000 });
  await second.screenshot({ path: join(OUT, `${scheme}-agent-on.png`) });
  await second.unrouteAll({ behavior: 'ignoreErrors' });

  // The banner of an agent that left. An agent counts as gone two minutes
  // after its last wait, so the answer says it rather than the clock.
  await second.route('**/api/events**', async (route) => {
    const answer = await route.fetch({ timeout: 0 });
    await route.fulfill({ response: answer, json: { ...(await answer.json()), left: true } });
  });
  await second.reload();
  await second.locator('.agent-left').waitFor({ timeout: 40_000 });
  await second.screenshot({ path: join(OUT, `${scheme}-agent-left.png`) });
  await second.unrouteAll({ behavior: 'ignoreErrors' });

  // The banner of a server that stopped. The requests fail rather than the
  // server stopping, because the next scheme still reads it.
  await second.route('**/api/events**', (route) => route.abort());
  await second.locator('.stopped').waitFor({ timeout: 40_000 });
  await second.screenshot({ path: join(OUT, `${scheme}-stopped.png`) });

  await second.close();

  // Two versions on two bases: the lines that the rebase brought, apart
  // from the work of the change.
  const third = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
    colorScheme: scheme,
  });
  await third.goto(rebased.url);
  await openChange(third, /docs: rename the document/);
  await third.locator('#base-of').selectOption('ps:1');
  await openFile(third, 'new-name.md');
  await third.screenshot({ path: join(OUT, `${scheme}-rebase.png`) });
  await useSplit(third);
  await third.screenshot({ path: join(OUT, `${scheme}-rebase-split.png`) });
  await third.close();

  // The Gerrit-like layout: a file open under its row, then on its page.
  const fourth = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
    colorScheme: scheme,
  });
  await fourth.goto(gerritLike.url);
  await openChange(fourth, /net: retry the read/);
  await fourth.locator('.work .file-row', { hasText: 'net.blk' }).click();
  // Vue drops the class at the end of the unfold.
  await fourth.locator('.unfold-box:not(.unfold-enter-active)').waitFor();
  await fourth.screenshot({ path: join(OUT, `${scheme}-gerrit-like.png`) });
  await fourth
    .locator('.work .file-row', { hasText: 'net.blk' })
    .getByRole('button', { name: /net\.blk/ })
    .click();
  await fourth.locator('.file-head-bar').waitFor();
  await settled(fourth);
  await fourth.screenshot({ path: join(OUT, `${scheme}-gerrit-like-file.png`) });
  await fourth.getByRole('button', { name: 'Up' }).click();
  await fourth.getByRole('tab', { name: /^Comments/ }).click();
  await fourth.locator('.comments-tab').waitFor();
  await fourth.screenshot({ path: join(OUT, `${scheme}-gerrit-like-comments.png`) });
  await fourth.close();

  // A phone: one column, the series in a drawer, the buttons of the bar in
  // a menu, and the rendered page under the diff.
  const phone = await browser.newPage({
    viewport: { width: 390, height: 844 },
    colorScheme: scheme,
    hasTouch: true,
    isMobile: true,
  });
  await phone.goto(server.url);
  await phone.getByRole('button', { name: 'The series' }).tap();
  await phone
    .locator('.side')
    .getByRole('button', { name: /long: touch two places/ })
    .tap();
  await phone.screenshot({ path: join(OUT, `${scheme}-phone-drawer.png`) });
  await phone.locator('.side .file-row', { hasText: 'long.c' }).tap();
  await expect(phone.locator('.file-bar h2')).toContainText('long.c');
  await phone.screenshot({ path: join(OUT, `${scheme}-phone-diff.png`) });
  await phone.getByRole('button', { name: 'More actions' }).tap();
  await phone.screenshot({ path: join(OUT, `${scheme}-phone-menu.png`) });
  await phone.getByRole('button', { name: 'More actions' }).tap();
  await phone.getByRole('button', { name: 'The series' }).tap();
  await phone
    .locator('.side')
    .getByRole('button', { name: /docs: rework the guide/ })
    .tap();
  await phone.locator('.side .file-row', { hasText: 'guide.md' }).tap();
  await phone.getByRole('button', { name: 'Show rendered' }).tap();
  await phone.locator('.md-doc [data-lines]').first().waitFor();
  await phone.locator('.rendered-pane').scrollIntoViewIfNeeded();
  await phone.screenshot({ path: join(OUT, `${scheme}-phone-rendered.png`) });
  await phone.getByRole('button', { name: 'Hide rendered' }).tap();
  await phone.goto(gerritLike.url);
  await phone
    .getByRole('button', { name: /net: retry the read/ })
    .first()
    .tap();
  await phone.locator('.file-row').first().waitFor();
  await settled(phone);
  await phone.screenshot({ path: join(OUT, `${scheme}-phone-gerrit-like.png`), fullPage: true });
  await phone.close();
  // The agent in its pane, beside the diff.
  const fifth = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
    colorScheme: scheme,
  });
  await fifth.goto(agentic.url);
  await openLongFile(fifth);
  await fifth.getByRole('button', { name: 'Agent', exact: true }).click();
  await fifth.locator('.xterm-rows', { hasText: 'while (tries--)' }).waitFor();
  await fifth.screenshot({ path: join(OUT, `${scheme}-agent-pane.png`) });
  await fifth.close();

  // On a phone, the pane covers the review.
  const sixth = await browser.newPage({
    viewport: { width: 390, height: 844 },
    colorScheme: scheme,
    hasTouch: true,
    isMobile: true,
  });
  await sixth.goto(agentic.url);
  await sixth.getByRole('button', { name: 'More actions' }).tap();
  await sixth.getByRole('button', { name: 'Agent', exact: true }).tap();
  await sixth.locator('.xterm-rows', { hasText: 'A fake agent' }).waitFor();
  await sixth.screenshot({ path: join(OUT, `${scheme}-phone-agent-pane.png`) });
  await sixth.close();
}

// The bundled themes. A theme sets its own mode, so one picture each.
for (const theme of bundled) {
  const page = await browser.newPage({ viewport: { width: 1600, height: 1000 } });
  await page.goto(themed.url);
  await pickTheme(page, theme);
  await openLongFile(page);
  await page.screenshot({ path: join(OUT, `theme-${theme}-unified.png`) });
  await openChange(page, /Merge branch side into main/);
  await openFile(page, 'net.blk');
  await page.screenshot({ path: join(OUT, `theme-${theme}-merge.png`) });
  await page.close();
}

await browser.close();
pictured.stop();
agentic.stop();
gerritLike.stop();
themed.stop();
rebased.stop();
other.stop();
server.stop();
console.log(`screenshots in ${OUT}`);
