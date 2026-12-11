import { setTimeout as wait } from 'node:timers/promises';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { expect, type Page, type Request, type TestInfo } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

export const agentPath = '/agents/agt_contract';
export const settledReply = 'The synthetic conversation is complete.';
export const recurringBudget: Readonly<Record<string, number>> = {
  '/auth/session': 20,
  '/api/v1/resource-access/agent/agt_contract': 20,
  '/api/v1/sandboxes/sbx_route': 10,
  '/api/agent-manager/v1/agents/agt_contract/access-requests': 10,
};

export async function routeSettledConversation(page: Page, baseURL: string) {
  const fixture = new LocalAgentV2();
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
    async close() {
      clearInterval(keepalive);
      await fixture.close(page);
    },
  };
}

export function recordReadActivity(page: Page) {
  const starts: { at: number; endpoint: string }[] = [];
  const browserErrors: string[] = [];
  const onRequest = (request: Request) => {
    const { pathname } = new URL(request.url());
    if (pathname.startsWith('/api/') || pathname.startsWith('/auth/'))
      starts.push({ at: performance.now(), endpoint: pathname });
  };
  page.on('request', onRequest);
  page.on('pageerror', (error) => browserErrors.push(error.name));
  page.on('console', (message) => {
    if (message.type() === 'error') browserErrors.push('console error');
  });
  return {
    browserErrors,
    between(start: number, end: number) {
      const observed = starts.filter(({ at }) => at >= start && at < end);
      const totalByEndpoint: Record<string, number> = {};
      const minuteBuckets = Array.from({ length: Math.ceil((end - start) / 60_000) }, () => 0);
      for (const { endpoint, at } of observed) {
        totalByEndpoint[endpoint] = (totalByEndpoint[endpoint] ?? 0) + 1;
        minuteBuckets[Math.floor((at - start) / 60_000)]!++;
      }
      return { starts: observed.length, totalByEndpoint, minuteBuckets };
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
    document.dispatchEvent(new Event('visibilitychange'));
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

const idleWindowMs = 600_000;
const hiddenWindowMs = 65_000;
const agentV2Path = '/api/v2/agents/agt_contract';
const conversationStream = `${agentV2Path}/events`;
const accountPath = '/auth/session';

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
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  const { fixture, close } = await routeSettledConversation(page, baseURL!);
  const activity = recordReadActivity(page);
  const foregroundAccount = heldResponse();
  const holdAccount = mode === 'candidate' && foreground === 'held';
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
    const start = performance.now();
    const visibleWindow = foreground === 'prompt' ? idleWindowMs : 0;
    if (visibleWindow) await wait(visibleWindow);
    const idle = activity.between(start, start + visibleWindow);
    await sampleVisibility();
    const hiddenStart = performance.now();
    await emulateHidden(page, true);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('hidden');
    await wait(Math.max(0, hiddenStart + hiddenWindowMs - performance.now()));
    const hiddenStreamCount = fixture.streams.size;
    const hidden = activity.between(hiddenStart, hiddenStart + hiddenWindowMs);
    if (holdAccount) {
      await page.route(`**${accountPath}`, async (route) => {
        await foregroundAccount.ready;
        await route.fallback();
      });
    }
    const returnedAt = performance.now();
    await emulateHidden(page, false);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('visible');
    if (holdAccount) {
      await expect
        .poll(() => activity.between(returnedAt, performance.now()).totalByEndpoint[accountPath])
        .toBe(1);
      await wait(250);
      expect(fixture.streams.size).toBe(0);
      foregroundAccount.release();
    }
    await expect.poll(() => fixture.streams.size).toBe(1);
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
    await wait(1500);
    const returnActivity = activity.between(returnedAt, performance.now());
    const counts = testInfo.outputPath('read-counts.json');
    await mkdir(dirname(counts), { recursive: true });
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
          browserErrors: activity.browserErrors,
        },
        null,
        2,
      ) + '\n',
    );
    await testInfo.attach('read-counts', { contentType: 'application/json', path: counts });
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.errors).toEqual([]);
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
      expect(returnActivity.totalByEndpoint[accountPath]).toBe(1);
      expect(returnActivity.totalByEndpoint[conversationStream]).toBe(1);
      const resumed = fixture.reads
        .filter((path) => path.startsWith(`${conversationStream}?`))
        .at(-1);
      expect(new URLSearchParams(resumed?.split('?')[1]).get('after_cursor')).toBe(
        fixture.items.at(-1)?.cursor,
      );
      for (const endpoint of ['events/head', 'events/snapshot', 'command-reviews', 'queued-inputs'])
        expect(returnActivity.totalByEndpoint[`${agentV2Path}/${endpoint}`]).toBeUndefined();
    }
  } catch (error) {
    await testInfo.attach('read-check-diagnostic', {
      contentType: 'application/json',
      body: JSON.stringify({
        requests: activity.between(0, performance.now()),
        browserErrors: activity.browserErrors,
        fixtureErrors: fixture.errors,
        unsupportedPaths: fixture.boundary.unexpected,
      }),
    });
    await testInfo.attach('conversation-at-failure', {
      contentType: 'image/png',
      body: await page.screenshot(),
    });
    throw error;
  } finally {
    foregroundAccount.release();
    await close();
  }
}
