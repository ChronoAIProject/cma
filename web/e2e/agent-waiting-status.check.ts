import { expect, test, type Browser, type Page, type TestInfo } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const waiting = 'Waiting for more activity';
const activity = (page: Page) =>
  page.getByRole('region', { name: 'What the agent is working through' });
const disclosure = (page: Page) => activity(page).getByRole('button', { name: 'View activity' });
const composer = (page: Page) => page.getByRole('textbox', { name: 'Message' });
const header = (page: Page) => page.locator('[data-agent-toolbar]');

async function expectTerminalHeader(
  page: Page,
  fixture: LocalAgentV2,
  at: string,
  label: 'Ready' | 'This turn failed',
) {
  fixture.append({ type: 'status_changed', from: 'working', to: 'ready' }, null, at);
  await expect(header(page).getByText(label, { exact: true })).toBeVisible();
}

async function geometry(page: Page) {
  return page.evaluate(() => ({
    width: document.documentElement.scrollWidth,
    toolbarTop: document.querySelector('[data-agent-toolbar]')?.getBoundingClientRect().top,
    composerTop: document.querySelector('.agent-surface__input')?.getBoundingClientRect().top,
    activityTop: document.querySelector('.thinking__key')?.getBoundingClientRect().top,
  }));
}

async function activityControls(page: Page) {
  const label = activity(page).getByRole('status');
  const [clock, toggle, phase] = await Promise.all([
    activity(page).locator('.thinking__elapsed').boundingBox(),
    disclosure(page).boundingBox(),
    label.boundingBox(),
  ]);
  if (!clock || !toggle || !phase) throw new Error('Expected the complete activity row');
  expect(clock.x + clock.width).toBeLessThan(toggle.x);
  expect(toggle.x + toggle.width).toBeLessThan(phase.x);
  expect(phase.y).toBeLessThan(toggle.y + toggle.height);
  expect(phase.y + phase.height).toBeGreaterThan(toggle.y);
  expect(await label.evaluate((element) => element.getClientRects().length)).toBe(1);
  return { clock: { x: clock.x, y: clock.y }, toggle: { x: toggle.x, y: toggle.y } };
}

async function capture(page: Page, info: TestInfo, name: string) {
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  await page.screenshot({ path: info.outputPath(`${name}.png`) });
  const positions = await geometry(page);
  expect(positions.width).toBe(page.viewportSize()?.width);
  await info.attach(name, { contentType: 'application/json', body: JSON.stringify(positions) });
  return positions;
}

async function openFixture({
  browser,
  baseURL,
  viewport,
  theme,
  settled,
}: {
  browser: Browser;
  baseURL: string;
  viewport: { width: number; height: number };
  theme: 'light' | 'dark';
  settled: boolean;
}) {
  const page = await browser.newPage({ viewport, reducedMotion: 'reduce', colorScheme: theme });
  const fixture = new LocalAgentV2();
  const start = Date.parse(fixture.started);
  const at = (seconds: number) => new Date(start + seconds * 1000).toISOString();
  fixture.boundary.agent = {
    ...fixture.boundary.agent,
    title: 'Release review',
    status: 'working',
  };
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({
    type: 'message',
    role: 'user',
    content: 'Review the handoff and prepare a summary.',
  });
  fixture.append(
    {
      type: 'tool_started',
      call_id: 'review',
      title: 'Read handoff',
      kind: 'read',
      status: 'running',
    },
    null,
    at(2),
  );
  const settle = () =>
    fixture.append(
      {
        type: 'tool_updated',
        call_id: 'review',
        status: 'completed',
        title: null,
      },
      null,
      at(3),
    );
  if (settled) settle();
  const close = async () => {
    const context = page.context();
    await fixture.close(page);
    await context.close();
    expect(fixture.boundary.unexpected).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.errors).toEqual([]);
  };
  try {
    await page.clock.install({ time: start - 60_000 });
    await page.clock.pauseAt(new Date(at(settled ? 3 : 2)));
    await page.addInitScript(
      (appearance) => localStorage.setItem('cma:appearance', appearance),
      theme,
    );
    await fixture.route(page, baseURL);
    await page.goto(new URL('/agents/agt_contract', baseURL).href);
    await expect.poll(() => fixture.streams.size).toBe(1);
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    await expect(composer(page)).toBeVisible();
    return { page, fixture, at, settle, close };
  } catch (error) {
    await close();
    throw error;
  }
}

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Agent activity at ${viewport.width}×${viewport.height} in ${theme}`, async ({
      browser,
      baseURL,
    }, info) => {
      if (!baseURL) throw new Error('A loopback preview is required');
      const options = { browser, baseURL, viewport, theme };
      const main = await openFixture({ ...options, settled: false });
      const { page, fixture, at, settle } = main;
      const label = activity(page).getByRole('status');
      try {
        await expect(label).toHaveText('Running a tool');
        const before = await capture(page, info, '01-running');
        const beforeControls = await activityControls(page);
        const captureStable = async (name: string, phase: string) => {
          await expect(label).toHaveText(phase);
          expect(await capture(page, info, name)).toEqual(before);
        };
        await page.clock.fastForward(1000);
        settle();
        await captureStable('02-waiting', waiting);
        expect(await activityControls(page)).toEqual(beforeControls);
        await expect(header(page).getByText('Working', { exact: true })).toBeVisible();
        await expect(
          page.getByRole('button', { name: 'Stop response', exact: true }),
        ).toBeEnabled();

        await disclosure(page).focus();
        await page.keyboard.press('Enter');
        await expect(disclosure(page)).toHaveAttribute('aria-expanded', 'true');
        await expect(activity(page).getByText(waiting, { exact: true })).toHaveCount(2);
        await capture(page, info, '03-expanded');
        await page.keyboard.press('Space');
        await expect(disclosure(page)).toBeFocused();
        await expect(disclosure(page)).toHaveAttribute('aria-expanded', 'false');

        await page.clock.fastForward(300_000);
        await captureStable('04-observed-silence', 'No new activity seen here');
        await expect(activity(page)).toContainText('for 5m');
        await page.clock.fastForward(160_000);
        await page.reload();
        await expect.poll(() => fixture.streams.size).toBe(1);
        await captureStable('05-reloaded', waiting);

        await page.clock.fastForward(1000);
        fixture.live('text_delta', 'The handoff summary is ready to review.', 1, at(464.05));
        await captureStable('06-reply-resumes', 'Responding');
        await page.clock.fastForward(1000);
        fixture.live('reasoning_summary_delta', 'Checking the last open item.');
        await captureStable('07-reasoning-resumes', 'Thinking');

        fixture.append(
          {
            type: 'message',
            role: 'assistant',
            content: 'The handoff summary is ready to review.',
          },
          null,
          at(465),
        );
        fixture.append({ type: 'turn_completed', turn_sequence: 1 }, null, at(465));
        await expect(activity(page)).toHaveCount(0);
        await expectTerminalHeader(page, fixture, at(465), 'Ready');
        await capture(page, info, '08-completed');
      } finally {
        await main.close();
      }

      const failed = await openFixture({ ...options, settled: true });
      try {
        await expect(activity(failed.page).getByRole('status')).toHaveText(waiting);
        failed.fixture.append(
          {
            type: 'turn_failed',
            turn_sequence: 1,
            failure: { class: 'runtime', detail: 'Synthetic failure' },
          },
          null,
          failed.at(3),
        );
        await expect(failed.page.getByText('Agent run failed', { exact: true })).toBeVisible();
        await expect(activity(failed.page)).toHaveCount(0);
        await expectTerminalHeader(failed.page, failed.fixture, failed.at(3), 'This turn failed');
        await capture(failed.page, info, '09-failed');
      } finally {
        await failed.close();
      }

      const stopped = await openFixture({ ...options, settled: true });
      try {
        const stopLabel = activity(stopped.page).getByRole('status');
        await expect(stopLabel).toHaveText(waiting);
        const before = await geometry(stopped.page);
        await stopped.page.getByRole('button', { name: 'Stop response', exact: true }).click();
        await expect(stopLabel).toHaveText('Stopping…');
        expect(await capture(stopped.page, info, '10-stopping')).toEqual(before);
        stopped.fixture.append({ type: 'turn_cancelled', turn_sequence: 1 }, null, stopped.at(3));
        await expect(activity(stopped.page)).toHaveCount(0);
        await expect(composer(stopped.page)).toBeFocused();
        await expectTerminalHeader(stopped.page, stopped.fixture, stopped.at(3), 'Ready');
        await capture(stopped.page, info, '11-stopped');
        expect(stopped.fixture.writes).toHaveLength(1);
      } finally {
        await stopped.close();
      }
    });
  }
}
