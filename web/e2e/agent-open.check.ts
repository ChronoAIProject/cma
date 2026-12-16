import { test, expect } from '@playwright/test';
import { cursor, LocalAgentV2 } from './agent-v2.fixture';
import { PerformanceObserver } from './ui-performance-observer';
import {
  observeAgentOpening,
  agentOpeningTimings,
  agentOpeningResources,
  renderedReadinessMark,
} from './agent-open-measurements';
import { writeFile } from 'node:fs/promises';
import { bindOpeningBuild } from './agent-open-binding';

const firstTextSendEnabled = process.env.CMA_OPEN_FIRST_TEXT_SEND === '1';
const openingBudgetMs = 1000;
const savedOpeningDraft = 'Saved opening measurement draft';

for (const blocker of [
  'hidden answer',
  'aria-disabled Send',
  'disabled fieldset',
  'history still loading',
] as const) {
  test(`LOCAL opening readiness waits for ${blocker}`, async ({ page }) => {
    const answer = `<p ${blocker === 'hidden answer' ? 'hidden data-opening-blocker' : ''}>
      Previous recorded answer</p>`;
    const editor = `<textarea aria-label="Message">${savedOpeningDraft}</textarea>`;
    const send = '<button aria-label="Send message">Send</button>';
    const historyReady = blocker !== 'history still loading';
    await observeAgentOpening(page, { draft: savedOpeningDraft, start: 'agent-link' });
    await page.route('**/opening-readiness-fixture', (route) =>
      route.fulfill({
        contentType: 'text/html',
        body: `<!doctype html>
          <a href="/agents/agt_contract">Open Agent</a>
          <main class="agent-surface" data-history-ready="${historyReady}" hidden>
            <article data-message-key="answer">
              <span>Assistant</span>
              <div class="agent-content">${answer}</div>
            </article>
            ${blocker === 'disabled fieldset' ? `<fieldset disabled data-opening-blocker>${editor}</fieldset>` : editor}
            ${blocker === 'aria-disabled Send' ? `<div aria-disabled="true" data-opening-blocker>${send}</div>` : send}
          </main>`,
      }),
    );
    await page.goto('/opening-readiness-fixture');
    await page.getByRole('link', { name: 'Open Agent' }).evaluate((link, delay) => {
      if (!(link instanceof HTMLAnchorElement)) throw new Error('Missing Agent opener link');
      const surface = document.querySelector<HTMLElement>('.agent-surface');
      if (!surface) throw new Error('Incomplete readiness fixture');
      const blocked = surface.querySelector('[data-opening-blocker]');
      link.addEventListener('click', (event) => event.preventDefault(), { once: true });
      link.click();
      surface.hidden = false;
      setTimeout(() => {
        blocked?.removeAttribute('hidden');
        blocked?.removeAttribute('aria-disabled');
        blocked?.removeAttribute('disabled');
        surface.dataset.historyReady = 'true';
      }, delay);
    }, openingBudgetMs + 200);
    await page.waitForFunction(
      (mark) => performance.getEntriesByName(mark, 'mark').length > 0,
      renderedReadinessMark,
    );
    const { renderedReady } = await agentOpeningTimings(page);
    expect(renderedReady, `Readiness must wait for ${blocker}`).toBeGreaterThan(openingBudgetMs);
  });
}

for (const mode of [
  'cold',
  'list',
  'hover',
  'retained',
  'slow-history',
  'slow-sandbox',
  'slow-connections',
] as const) {
  test(`LOCAL Agent opening ${mode}`, async ({ page, baseURL, browserName }, info) => {
    const fixture = new LocalAgentV2();
    const measureRenderedReadiness = !mode.startsWith('slow-');
    let openingCheckFinished = false;
    const observed = new PerformanceObserver(page);
    const recordBinding = await bindOpeningBuild(page);
    try {
      if (measureRenderedReadiness) {
        await page.addInitScript(
          ({ owner, text }) => {
            const agentId = 'agt_contract';
            const storageKey = `cma:agent-draft:${JSON.stringify([location.origin, owner, agentId])}`;
            sessionStorage.setItem(
              storageKey,
              JSON.stringify({
                version: 1,
                owner,
                agentId,
                revision: 'opening',
                text,
                attachments: [],
              }),
            );
          },
          { owner: fixture.owner, text: savedOpeningDraft },
        );
      }
      await observeAgentOpening(
        page,
        measureRenderedReadiness
          ? { draft: savedOpeningDraft, start: mode === 'cold' ? 'navigation' : 'agent-link' }
          : undefined,
      );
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
      if (mode === 'list' || mode === 'hover' || mode === 'retained') {
        if (mode === 'retained') {
          await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
          await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
          await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
          await expect(page.locator('.agent-surface')).toHaveAttribute(
            'data-history-ready',
            'true',
          );
          await page.getByRole('link', { name: 'CMA home', exact: true }).click();
        } else await page.goto('/', { waitUntil: 'domcontentloaded' });
        const link = page.locator('.agent-navigation a[href="/agents/agt_contract"]');
        await expect(link).toBeVisible();
        if (mode === 'hover') {
          observed.begin('intent');
          await link.hover();
          await page.waitForTimeout(500);
        }
        observed.begin('open');
        await link.click();
      } else {
        observed.begin('open');
        await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
      }
      const input = page.getByRole('textbox', { name: 'Message', exact: true });
      // Observe publication each frame instead of adding assertion retry backoff
      // to the elapsed clock. Keep the same visibility assertion and deadline.
      await page.waitForFunction(
        () => !!document.querySelector('.agent-surface textarea')?.getClientRects().length,
        undefined,
        { timeout: 5000 },
      );
      await expect(input).toBeVisible();
      // Two frames include the browser's rendering opportunity after DOM publication.
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      observed.mark('meaningfulPaint');
      if (measureRenderedReadiness) {
        await page.waitForFunction(
          (mark) => performance.getEntriesByName(mark, 'mark').length > 0,
          renderedReadinessMark,
          { timeout: 5000 },
        );
      }
      await input.fill('Unsent opening measurement');
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      if (firstTextSendEnabled && mode === 'slow-connections')
        expect(openingCheckFinished).toBe(false);
      observed.mark('inputReady');
      await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
      observed.mark('content');
      await page.waitForFunction(
        () => document.querySelector('.agent-surface__history-notice') === null,
        undefined,
        { timeout: 5000 },
      );
      await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
      await expect(page.locator('.agent-surface')).toHaveAttribute('data-history-ready', 'true');
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      // The completion boundary observes all content and control predicates in
      // one browser task after rendering, rather than retaining earlier flags.
      expect(
        await page.evaluate(() => {
          const surface = document.querySelector('.agent-surface');
          const editor = surface?.querySelector('textarea');
          const send = surface?.querySelector<HTMLButtonElement>(
            'button[aria-label="Send message"]',
          );
          return {
            visible: !!editor?.getClientRects().length,
            enabled: !!editor && !editor.disabled && !!send && !send.disabled,
            draft: editor?.value,
            content: surface?.textContent?.includes('Previous recorded answer'),
            historyComplete:
              surface?.getAttribute('data-history-ready') === 'true' &&
              surface.querySelector('.agent-surface__history-notice') === null,
          };
        }),
      ).toEqual({
        visible: true,
        enabled: true,
        draft: 'Unsent opening measurement',
        content: true,
        historyComplete: true,
      });
      observed.mark('openingComplete');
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
      // Injected two-second dependencies exercise behavior, not the warm fixture
      // budget. Preserve their full timings without redefining completion.
      if (measureRenderedReadiness) {
        const elapsed = timings.renderedReady;
        if (elapsed === undefined) throw new Error('Missing rendered readiness timing');
        expect(
          elapsed,
          `${browserName} ${mode} rendered readiness took ${elapsed.toFixed(2)} ms (budget ${openingBudgetMs} ms)`,
        ).toBeLessThanOrEqual(openingBudgetMs);
      }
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
