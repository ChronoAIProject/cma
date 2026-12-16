import { setTimeout as wait } from 'node:timers/promises';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { expect, type Locator, type Page, type TestInfo } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { accountPath, agentV2Path, recordReadActivity } from './fe-auth-reads.diagnostics';

export const agentPath = '/agents/agt_contract';
export const settledReply = 'The synthetic conversation is complete.';
export const recurringBudget: Readonly<Record<string, number>> = {
  '/auth/session': 20,
  '/api/v1/resource-access/agent/:agent': 20,
  '/api/v1/sandboxes/:sandbox': 10,
  '/api/agent-manager/v1/agents/:agent/access-requests': 10,
};

export async function routeSettledConversation(page: Page, baseURL: string) {
  const fixture = new LocalAgentV2();
  const activity = recordReadActivity(page, baseURL);
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  fixture.append({ type: 'message', role: 'user', content: 'Read the synthetic workspace.' });
  fixture.append({ type: 'message', role: 'assistant', content: settledReply });
  fixture.append({ type: 'turn_completed', turn_sequence: 1 });
  await fixture.route(page, baseURL);
  const keepalive = setInterval(() => {
    for (const stream of fixture.streams) stream.write(': idle measurement\n\n');
  }, 1000);
  return {
    fixture,
    activity,
    async close() {
      clearInterval(keepalive);
      activity.expectCancellation('closing');
      await fixture.close(page);
      activity.assertClean();
      expect(fixture.boundary.unexpected.length, 'Unexpected fixture requests').toBe(0);
      expect(fixture.boundary.errors.length, 'Startup fixture errors').toBe(0);
      expect(fixture.errors.length, 'Agent fixture errors').toBe(0);
    },
  };
}

export async function emulateHidden(page: Page, hidden: boolean) {
  await page.evaluate((next) => {
    if (next) {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' });
      Object.defineProperty(document, 'hidden', { configurable: true, value: true });
    } else {
      Reflect.deleteProperty(document, 'visibilityState');
      Reflect.deleteProperty(document, 'hidden');
    }
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
    if (!next) {
      window.dispatchEvent(new Event('focus'));
      window.dispatchEvent(new Event('online'));
    }
  }, hidden);
}

export async function recordLayout(page: Page) {
  await page.addInitScript(() => {
    const audit = {
      cls: 0,
      falseTerminal: [] as string[],
      selectors: [] as string[],
      frames: [] as Record<string, number[]>[],
      shifts: [] as { value: number; elements: string[] }[],
    };
    Object.assign(window, { feLayoutAudit: audit });
    const terminal = /Sandbox\s*[·•-]?\s*(?:Terminated|Deleted|Retired)/i;
    const observeText = (text: string | null) => {
      const match = text?.match(terminal);
      if (match) audit.falseTerminal.push(match[0]);
    };
    new MutationObserver((records) => {
      for (const record of records) {
        if (record.type === 'characterData') {
          observeText(record.oldValue);
          observeText(record.target.textContent);
        }
        for (const node of record.addedNodes) observeText(node.textContent);
      }
    }).observe(document, {
      subtree: true,
      childList: true,
      characterData: true,
      characterDataOldValue: true,
    });
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        const shift = entry as PerformanceEntry & {
          value: number;
          hadRecentInput: boolean;
          sources: { node: Node | null }[];
        };
        if (!shift.hadRecentInput) {
          audit.cls += shift.value;
          audit.shifts.push({
            value: shift.value,
            elements: shift.sources.map(({ node }) =>
              node instanceof Element
                ? `${node.localName}.${node.classList[0] ?? ''}`
                : (node?.nodeName ?? ''),
            ),
          });
        }
      }
    }).observe({ type: 'layout-shift', buffered: true });
    const tick = () => {
      if (audit.selectors.length > 0) {
        const measurements: Record<string, number[]> = {};
        for (const selector of audit.selectors) {
          const element = document.querySelector(selector);
          const box = element?.getBoundingClientRect();
          if (box && box.width && box.height)
            measurements[selector] = [box.x, box.y, box.width, box.height];
        }
        audit.frames.push(measurements);
      }
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

interface LayoutAudit {
  cls: number;
  falseTerminal: string[];
  selectors: string[];
  frames: Record<string, number[]>[];
  shifts: { value: number; elements: string[] }[];
}
type LayoutWindow = Window & { feLayoutAudit: LayoutAudit };

export async function watchLandmarks(page: Page, selectors: string[]) {
  await page.evaluate((next) => {
    const audit = (window as unknown as LayoutWindow).feLayoutAudit;
    audit.selectors = next;
    audit.frames.length = 0;
    audit.shifts.length = 0;
    audit.cls = 0;
  }, selectors);
}

export async function layoutResult(page: Page) {
  const audit = await page.evaluate(() => (window as unknown as LayoutWindow).feLayoutAudit);
  const drift: Record<string, number> = {};
  for (const selector of audit.selectors) {
    const frames = audit.frames.flatMap((frame) => (frame[selector] ? [frame[selector]] : []));
    if (frames.length < 2) throw new Error(`Missing frames for ${selector}`);
    if (frames.length !== audit.frames.length)
      throw new Error(`${selector} disappeared during the transition`);
    const from = frames[0]!;
    drift[selector] = Math.max(
      ...frames.flatMap((frame) =>
        frame.map((coordinate, index) => Math.abs(coordinate - from[index]!)),
      ),
    );
  }
  return { cls: audit.cls, drift, falseTerminal: audit.falseTerminal, shifts: audit.shifts };
}

export async function holdSubscriptionConnection(page: Page, owner: string) {
  const { ready, release } = heldResponse();
  let held = false;
  await page.route('**/auth/connections/check', async (route) => {
    if (held) await ready;
    await route.fulfill({
      json: {
        ready: true,
        checked_at: new Date().toISOString(),
        owner,
        services: [
          {
            service: 'cma:codex-subscription',
            display_name: 'ChatGPT',
            kind: 'codex',
            state: 'satisfied',
            connection_mode: 'hosted',
          },
        ],
      },
    });
  });
  return {
    hold: () => {
      held = true;
    },
    release,
  };
}

export async function checkConnectionDialogLayout(
  page: Page,
  dialog: Locator,
  finishChecking: () => void,
) {
  const surface = '[role="dialog"][aria-label="Connect your accounts"]';
  const footer = `${surface} .modal__footer`;
  const action = dialog.getByRole('button', {
    name: 'Sign in to your ChatGPT subscription again',
  });
  await expect(action).toBeDisabled();
  await watchLandmarks(page, [surface, footer]);
  const before = await dialog.boundingBox();
  if (!before) throw new Error('The checking dialog has no layout');
  await wait(800);
  finishChecking();
  await expect(action).toBeEnabled();
  const after = await dialog.boundingBox();
  if (!after) throw new Error('The verified dialog has no layout');
  expect(after.x).toBeCloseTo(before.x, 0);
  expect(after.width).toBeCloseTo(before.width, 0);
  expect(after.height).toBeGreaterThan(before.height);
  await expect(action).toBeInViewport({ ratio: 1 });
  const connection = await layoutResult(page);
  expect(connection.falseTerminal).toEqual([]);
  return { connection, dialogBounds: { before, after } };
}

const idleWindowMs = 600_000;
const hiddenWindowMs = 65_000;
const conversationStream = `${agentV2Path}/events`;
const queuePath = `${agentV2Path}/queued-inputs`;

export function queueBudgetCounts(
  activity: ReturnType<ReturnType<typeof recordReadActivity>['between']>,
) {
  return [accountPath, queuePath, conversationStream].map(
    (endpoint) => activity.totalByEndpoint[endpoint] ?? 0,
  );
}

export function heldResponse() {
  let release!: () => void;
  const ready = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { ready, release };
}

export async function checkIdleReadBudget(
  { page, baseURL }: { page: Page; baseURL?: string },
  testInfo: TestInfo,
  foreground: 'prompt' | 'held' = 'prompt',
) {
  const sourceSha = process.env.FE_1C_SOURCE_SHA;
  const mode = process.env.FE_1C_MEASUREMENT_MODE ?? 'candidate';
  if (!sourceSha || !/^[a-f0-9]{40}$/.test(sourceSha))
    throw new Error('FE_1C_SOURCE_SHA must identify the preview build.');
  if (mode !== 'baseline' && mode !== 'candidate')
    throw new Error('FE_1C_MEASUREMENT_MODE must be baseline or candidate.');
  const build = await page.request.get('/build-info.json');
  await expect(build).toBeOK();
  expect(await build.json()).toMatchObject({ revision: sourceSha });
  if (page.context().browser()?.browserType().name() === 'chromium') {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  } else {
    await page.bringToFront();
  }
  const { fixture, close, activity } = await routeSettledConversation(page, baseURL!);
  const foregroundAccount = heldResponse();
  const renewalStarted = heldResponse();
  const holdAccount = foreground === 'held';
  const visibility: { at: number; state: string }[] = [];
  const sampleVisibility = async () =>
    visibility.push({
      at: performance.now(),
      state: await page.evaluate(() => document.visibilityState),
    });
  try {
    await page.goto(agentPath);
    await expect(page.getByText(settledReply)).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
    await expect.poll(() => fixture.streams.size).toBe(1);
    await sampleVisibility();
    expect(visibility[0]?.state).toBe('visible');
    await wait(1500);
    activity.setPhase('visible');
    const start = performance.now();
    const visibleWindow = foreground === 'prompt' ? idleWindowMs : 0;
    if (visibleWindow) await wait(visibleWindow);
    const idle = activity.between(start, start + visibleWindow);
    await sampleVisibility();
    activity.expectCancellation('hidden');
    const hiddenStart = performance.now();
    await emulateHidden(page, true);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('hidden');
    await wait(Math.max(0, hiddenStart + hiddenWindowMs - performance.now()));
    const hiddenStreamCount = fixture.streams.size;
    const hidden = activity.between(hiddenStart, hiddenStart + hiddenWindowMs);
    if (holdAccount) {
      await page.route(`**${accountPath}`, async (route) => {
        renewalStarted.release();
        await foregroundAccount.ready;
        await route.fallback();
      });
    }
    activity.setPhase('return');
    const returnedAt = performance.now();
    await emulateHidden(page, false);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('visible');
    if (holdAccount) {
      await renewalStarted.ready;
      await wait(250);
      if (mode === 'candidate') {
        expect(queueBudgetCounts(activity.between(returnedAt, performance.now()))).toEqual([
          1, 0, 0,
        ]);
        expect(fixture.streams.size).toBe(0);
      }
      foregroundAccount.release();
    }
    await expect.poll(() => fixture.streams.size).toBe(1);
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
    await wait(1500);
    const returnActivity = activity.between(returnedAt, performance.now());
    const counts = testInfo.outputPath('read-counts.json');
    await mkdir(dirname(counts), { recursive: true });
    const diagnostics = activity.diagnostics();
    await writeFile(
      counts,
      JSON.stringify(
        {
          sourceSha,
          mode,
          foreground,
          idle,
          hidden,
          hiddenStreamCount,
          returnActivity,
          visibility,
          ...diagnostics,
        },
        null,
        2,
      ) + '\n',
    );
    await testInfo.attach('read-counts', { contentType: 'application/json', path: counts });
    if (mode === 'candidate') {
      if (foreground === 'prompt') {
        expect(idle.starts).toBeLessThanOrEqual(60);
        expect(Object.keys(idle.totalByEndpoint).sort()).toEqual(
          Object.keys(recurringBudget).sort(),
        );
        for (const [endpoint, count] of Object.entries(idle.totalByEndpoint))
          expect(count, endpoint).toBeLessThanOrEqual(recurringBudget[endpoint]!);
      }
      expect(hidden.starts).toBe(0);
      expect(hiddenStreamCount).toBe(0);
      expect(queueBudgetCounts(returnActivity)).toEqual([3, 1, 1]);
      const resumed = fixture.reads
        .filter((path) => path.startsWith('/api/v2/agents/agt_contract/events?'))
        .at(-1);
      expect(new URLSearchParams(resumed?.split('?')[1]).get('after_cursor')).toBe(
        fixture.items.at(-1)?.cursor,
      );
      for (const endpoint of ['events/head', 'events/snapshot', 'command-reviews'])
        expect(returnActivity.totalByEndpoint[`${agentV2Path}/${endpoint}`]).toBeUndefined();
    }
  } catch (error) {
    await testInfo.attach('read-check-diagnostic', {
      contentType: 'application/json',
      body: JSON.stringify({
        requestCount: activity.between(0, performance.now()).starts,
        ...activity.diagnostics(),
        fixtureErrorCount: fixture.errors.length + fixture.boundary.errors.length,
        unexpectedRequestCount: fixture.boundary.unexpected.length,
      }),
    });
    throw error;
  } finally {
    foregroundAccount.release();
    await close();
  }
}
