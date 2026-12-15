import { test, expect } from '@playwright/test';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';
import { PerformanceObserver } from './ui-performance-observer';
import {
  observeAgentOpening,
  agentOpeningTimings,
  agentOpeningResources,
} from './agent-open-measurements';
import { writeFile } from 'node:fs/promises';
import { bindOpeningBuild } from './agent-open-binding';

const firstTextSendEnabled = process.env.CMA_OPEN_FIRST_TEXT_SEND === '1';

for (const mode of [
  'cold',
  'list',
  'hover',
  'retained',
  'slow-history',
  'slow-sandbox',
  'slow-connections',
] as const) {
  test(`LOCAL Agent opening ${mode}`, async ({ page, baseURL }, info) => {
    const fixture = new LocalAgentV2();
    let openingCheckFinished = false;
    const observed = new PerformanceObserver(page);
    const recordBinding = await bindOpeningBuild(page);
    try {
      const startOnClick = mode === 'list' || mode === 'hover' || mode === 'retained';
      const draft = 'Unsent opening measurement';
      await observeAgentOpening(page, startOnClick);
      await page.addInitScript((text) => {
        const owner = 'local-owner';
        const agentId = 'agt_contract';
        const key = `cma:agent-draft:${JSON.stringify([location.origin, owner, agentId])}`;
        sessionStorage.setItem(
          key,
          JSON.stringify({
            version: 1,
            owner,
            agentId,
            revision: 'opening',
            text,
            attachments: [],
          }),
        );
      }, draft);
      fixture.append({ type: 'message', role: 'assistant', content: 'Previous recorded answer' });
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/ui/task-experience', (route) =>
        route.fulfill({ status: 404, json: { code: 'not_found' } }),
      );
      await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
        route.fulfill({
          json: {
            object: 'cma.agent.event_head',
            schema_version: 1,
            agent_id: 'agt_contract',
            incarnation: 'a'.repeat(64),
            through_cursor: cursor(1),
            active_turn: null,
          },
        }),
      );
      await page.route('**/api/v1/agents/agt_contract/transcript', (route) =>
        route.fulfill({
          json: {
            agent_id: 'agt_contract',
            through_seq: 1,
            turns: [
              {
                turn_sequence: 1,
                started_at: fixture.started,
                owner_message: '',
                agent_messages: ['Previous recorded answer'],
                messages: [
                  {
                    sequence: 1,
                    role: 'assistant',
                    content: 'Previous recorded answer',
                    appended_at: fixture.started,
                  },
                ],
                outcome: { type: 'completed', at: fixture.started },
              },
            ],
          },
        }),
      );
      await page.route(/\/(api|auth)\//, async (route) => {
        const path = new URL(route.request().url()).pathname;
        const slow =
          (mode === 'slow-history' && /transcript|events\/snapshot/.test(path)) ||
          (mode === 'slow-sandbox' && path === '/api/v1/sandboxes/sbx_route') ||
          (mode === 'slow-connections' && path === '/auth/connections/check');
        await new Promise((resolve) => setTimeout(resolve, slow ? 2000 : 100));
        await route.fallback();
        if (mode === 'slow-connections' && path === '/auth/connections/check')
          openingCheckFinished = true;
      });
      if (startOnClick) {
        if (mode === 'retained') {
          await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
          await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
          await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
          await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveValue(
            draft,
          );
          await page.getByRole('link', { name: 'CMA home', exact: true }).click();
        } else await page.goto('/', { waitUntil: 'domcontentloaded' });
        const link = page.locator('.agent-navigation a[href="/agents/agt_contract"]');
        await expect(link).toBeVisible();
        if (mode === 'hover') {
          observed.begin('intent');
          const prefetched = Promise.all(
            ['snapshot', 'head'].map((part) =>
              page.waitForResponse(
                (response) =>
                  response.ok() &&
                  new URL(response.url()).pathname === `/api/v2/agents/agt_contract/events/${part}`,
              ),
            ),
          );
          await link.hover();
          for (const response of await prefetched) expect(await response.finished()).toBeNull();
        }
        observed.begin('open');
        await link.click();
      } else {
        observed.begin('open');
        await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
      }
      const input = page.getByRole('textbox', { name: 'Message', exact: true });
      await expect(input).toBeVisible();
      observed.mark('meaningfulPaint');
      await expect(input).toBeEditable();
      await expect(input).toHaveValue(draft);
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      if (firstTextSendEnabled && mode === 'slow-connections')
        expect(openingCheckFinished).toBe(false);
      observed.mark('inputReady');
      await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
      observed.mark('content');
      await page.waitForFunction(
        () => performance.getEntriesByName('cma:agent-open:renderedReady').length > 0,
        undefined,
        { timeout: 5000 },
      );
      await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
      observed.mark('openingComplete');
      const updatedDraft = `${draft} with an edit`;
      await input.fill(updatedDraft);
      await expect(input).toHaveValue(updatedDraft);
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      await expect.poll(() => fixture.streams.size).toBe(1);
      observed.mark('liveReady');
      expect(fixture.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(observed.errors).toEqual([]);
      const timings = await agentOpeningTimings(page);
      if (mode === 'slow-connections' && !firstTextSendEnabled) {
        // Connection verification fences Send; it must not hold completed content.
        expect(timings.content).toBeLessThan(timings.inputReady!);
        expect(timings.historyComplete).toBeLessThan(timings.inputReady!);
      }
      const openingPath = info.outputPath('opening.json');
      await writeFile(
        openingPath,
        JSON.stringify(
          {
            mode,
            source: process.env.CMA_OPEN_SOURCE,
            browser: await page.context().browser()?.version(),
            delayMs: 100,
            slowDelayMs: mode.startsWith('slow') ? 2000 : undefined,
            browserTimings: timings,
            resources: await agentOpeningResources(page),
            assertionTimings: Object.fromEntries(
              Object.entries(observed.marks).map(([name, value]) => [
                name,
                value - observed.marks.openStart!,
              ]),
            ),
          },
          null,
          2,
        ),
      );
      await info.attach('opening', { path: openingPath, contentType: 'application/json' });
      // The injected two-second delays exercise dependency ordering separately from the opening budget.
      if (!mode.startsWith('slow-')) expect(timings.renderedReady).toBeLessThanOrEqual(1000);
    } finally {
      try {
        await recordBinding(info);
        await observed.save(info);
      } finally {
        await fixture.close(page);
      }
    }
  });
}

test('LOCAL first text Send waits for its action check and the server receipt', async ({
  page,
  baseURL,
}) => {
  test.skip(!firstTextSendEnabled, 'Requires the compiled first Send intent switch');
  const fixture = new LocalAgentV2();
  fixture.holdInput = true;
  const checks: (() => void)[] = [];
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/api/v2/ui/task-experience', (route) =>
      route.fulfill({ status: 404, json: { code: 'not_found' } }),
    );
    await page.route('**/auth/connections/check', async (route) => {
      await new Promise<void>((resolve) => checks.push(resolve));
      await route.fallback();
    });
    await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
    const draft = page.getByRole('textbox', { name: 'Message', exact: true });
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    const message = 'First ordinary message from the local draft';
    await draft.fill(message);
    await expect.poll(() => checks.length).toBe(1);
    await expect(send).toBeEnabled();
    await send.dblclick();
    await expect(page.getByRole('button', { name: 'Cancel send' })).toBeVisible();
    await expect.poll(() => checks.length).toBe(2);
    await expect(draft).toHaveValue(message);
    expect(fixture.writes).toEqual([]);
    await expect(page.getByText('Sending…', { exact: true })).toHaveCount(0);

    const passive = page.waitForResponse(
      (response) => new URL(response.url()).pathname === '/auth/connections/check',
    );
    checks[0]!();
    await passive;
    await expect(page.getByText('Checking connections before sending…')).toBeVisible();
    expect(fixture.writes).toEqual([]);
    checks[1]!();
    await expect.poll(() => fixture.writes.length).toBe(1);
    expect(fixture.writes[0]).toMatchObject({
      path: '/api/v2/agents/agt_contract/responses',
      body: { input: message, stream: true },
    });
    expect(fixture.writes[0]?.key).toBeTruthy();
    const delivery = page
      .getByRole('article')
      .filter({ has: page.getByText(message, { exact: true }) })
      .locator('.message__delivery');
    await expect(delivery).toBeVisible();
    await expect(delivery).toHaveText('Sending…');
    fixture.acceptInput();
    await expect(delivery).toHaveText('Sent');
    await expect(draft).toHaveValue('');
    expect(fixture.writes).toHaveLength(1);
    expect(fixture.boundary.writes).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    for (const release of checks) release();
    await fixture.close(page);
  }
});
