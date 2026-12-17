import { mkdir, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { accountPath } from './fe-auth-reads.diagnostics';
import {
  agentPath,
  emulateHidden,
  heldResponse,
  queueBudgetCounts,
  routeSettledConversation,
  settledReply,
} from './fe-auth-reads.fixture';

const queueRoute = '**/api/v2/agents/agt_contract/queued-inputs*';
const input = 'Seeded before the connection gap';
const unavailable = {
  error: { type: 'server_error', code: 'unavailable', message: 'Unavailable', param: null },
};
const unavailableAccount = {
  code: 'identity_unavailable',
  detail: 'Account verification temporarily unavailable',
  retryable: true,
};

function online(page: Page, value: boolean) {
  return page.evaluate((next) => {
    Object.defineProperty(navigator, 'onLine', { configurable: true, value: next });
    window.dispatchEvent(new Event(next ? 'online' : 'offline'));
  }, value);
}

export function registerQueueRenewalCases() {
  for (const scenario of [
    'offline idle',
    'offline with remote row',
    'offline with hint',
    'colliding row',
    'refresh warm',
    'refresh evicted',
    'failed renewal',
  ] as const) {
    test(`queue renewal budget: ${scenario}`, async ({ page, baseURL }, info) => {
      const baseline = process.env.FE_1C_MEASUREMENT_MODE === 'baseline';
      const build = await page.request.get('/build-info.json');
      await expect(build).toBeOK();
      expect((await build.json()).revision).toBe(process.env.FE_1C_SOURCE_SHA);
      if (page.context().browser()?.browserType().name() === 'chromium') {
        const cdp = await page.context().newCDPSession(page);
        await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
      }
      const { fixture, activity, close } = await routeSettledConversation(page, baseURL!);
      const refresh = scenario === 'refresh warm' || scenario === 'refresh evicted';
      const offline = scenario.startsWith('offline');
      const distinct = scenario === 'offline with remote row' || scenario === 'offline with hint';
      const renewal = heldResponse();
      const stale = heldResponse();
      const firstQueue = heldResponse();
      const heldQueue = heldResponse();
      const accountStarted = heldResponse();
      let phase: 'startup' | 'refresh' | 'return' = 'startup';
      let accountReads = 0;
      let suspended: number[] | undefined;
      let beforeRenewal: number[] | undefined;
      let returnedAt: number | undefined;
      let returned: number[] | undefined;
      let retiredRequestAborted = false;
      let finishedQueueReads = 0;
      try {
        if (refresh) await page.clock.install();
        await page.route(queueRoute, async (route) => {
          if (phase === 'startup') {
            firstQueue.release();
            if (!refresh) return route.fallback();
            activity.expectFailure(route, 503);
            return route.fulfill({ status: 503, json: unavailable });
          }
          if (phase === 'refresh') {
            activity.expectQueueCancellation(route);
            const request = route.request();
            page.on('requestfailed', (failed) => {
              if (failed === request) retiredRequestAborted = true;
            });
            heldQueue.release();
            await stale.ready;
            return route.fallback();
          }
          return route.fallback();
        });
        await page.goto(agentPath);
        await expect(page.getByText(settledReply)).toBeVisible();
        await expect.poll(() => fixture.streams.size).toBe(1);
        await firstQueue.ready;
        if (refresh) {
          const button = page.getByRole('button', { name: 'Refresh queue', exact: true });
          await expect(button).toBeVisible();
          phase = 'refresh';
          await button.click();
          await heldQueue.ready;
        }
        if (scenario === 'offline with hint') {
          phase = 'refresh';
          fixture.append(
            { type: 'turn_started', turn_sequence: 5 },
            {
              command_id: 'cmd_active',
              response_id: 'resp_active',
              turn_sequence: 5,
            },
          );
          await heldQueue.ready;
          fixture.append({ type: 'turn_completed', turn_sequence: 5 });
          await expect(
            page.getByRole('button', { name: 'Queue message', exact: true }),
          ).toHaveCount(0);
          await page.waitForTimeout(300);
        }
        if (distinct || scenario === 'colliding row') {
          fixture.queued.enabled = true;
          fixture.queued.admit(input);
          if (distinct) {
            await page.route(queueRoute, (route) =>
              route.fulfill({
                json: {
                  object: 'cma.agent.queued_inputs',
                  agent_id: 'agt_contract',
                  data: fixture.queued.items().map((row) => ({
                    ...row,
                    response: {
                      ...row.response,
                      receipt: {
                        ...row.response.receipt,
                        command_id: 'cmd_seeded',
                        response_id: 'resp_seeded',
                        agent_order: 2,
                      },
                    },
                  })),
                  next_after: null,
                },
              }),
            );
          }
        }
        const gap = performance.now();
        activity.expectCancellation('hidden');
        if (offline) await online(page, false);
        else await emulateHidden(page, true);
        if (!baseline) await expect.poll(() => fixture.streams.size).toBe(0);
        if (refresh)
          await page.clock.fastForward(scenario === 'refresh evicted' ? 300_001 : 299_999);
        suspended = queueBudgetCounts(activity.between(gap, performance.now()));
        if (!baseline) expect(suspended).toEqual([0, 0, 0]);

        phase = 'return';
        await page.route(`**${accountPath}`, async (route) => {
          accountReads += 1;
          accountStarted.release();
          if (scenario === 'failed renewal' && accountReads === 1) {
            activity.expectFailure(route, 503);
            return route.fulfill({ status: 503, json: unavailableAccount });
          }
          await renewal.ready;
          return route.fallback();
        });
        returnedAt = performance.now();
        page.on('requestfinished', (request) => {
          if (new URL(request.url()).pathname === '/api/v2/agents/agt_contract/queued-inputs')
            finishedQueueReads++;
        });
        if (offline) await online(page, true);
        else await emulateHidden(page, false);
        await accountStarted.ready;
        await page.waitForTimeout(300);
        beforeRenewal = queueBudgetCounts(activity.between(returnedAt, performance.now()));
        if (!baseline) expect.soft(beforeRenewal).toEqual([1, 0, 0]);
        renewal.release();
        if (scenario === 'failed renewal' && !baseline) {
          await expect.poll(() => accountReads, { timeout: 6000 }).toBe(4);
        }
        await expect.poll(() => fixture.streams.size).toBe(1);
        if (!baseline) {
          await expect.poll(() => finishedQueueReads, { timeout: 7500 }).toBe(1);
          if (refresh) {
            await expect.poll(() => retiredRequestAborted).toBe(true);
            await expect(
              page.getByRole('button', { name: 'Refresh queue', exact: true }),
            ).toHaveCount(0);
          }
        }
        const row = page.getByRole('article', { name: 'Queued message 1', exact: true });
        if (!baseline && distinct) {
          await expect(row.getByText(input, { exact: true })).toBeVisible();
          await expect(row).toHaveCount(1);
        } else if (scenario === 'colliding row') {
          await expect(row).toHaveCount(0);
        }
        await page.waitForTimeout(scenario === 'failed renewal' && baseline ? 3800 : 1000);
        returned = queueBudgetCounts(activity.between(returnedAt, performance.now()));
        if (!baseline) {
          expect(returned).toEqual([scenario === 'failed renewal' ? 4 : 3, 1, 1]);
          const resumed = fixture.reads.filter((path) => path.includes('/events?')).at(-1);
          expect(new URLSearchParams(resumed?.split('?')[1]).get('after_cursor')).toBe(
            fixture.items.at(-1)?.cursor,
          );
          expect(fixture.writes).toEqual([]);
          if (distinct) {
            fixture.queued.enabled = false;
            const next = fixture.items.length + 1;
            fixture.append(
              { type: 'turn_started', turn_sequence: next },
              {
                command_id: 'cmd_seeded',
                response_id: 'resp_seeded',
                turn_sequence: next,
              },
            );
            fixture.append({ type: 'message', role: 'user', content: input });
            await expect(row).toHaveCount(0);
            await expect(page.getByText(input, { exact: true })).toHaveCount(1);
            expect(fixture.writes).toEqual([]);
          }
        }
      } finally {
        const receipt = info.outputPath('queue-budget.json');
        await mkdir(dirname(receipt), { recursive: true });
        await writeFile(
          receipt,
          JSON.stringify({
            scenario,
            suspended,
            beforeRenewal,
            returned:
              returned ??
              (returnedAt === undefined
                ? undefined
                : queueBudgetCounts(activity.between(returnedAt, performance.now()))),
            retiredRequestAborted,
            writes: fixture.writes.length,
          }),
        );
        stale.release();
        renewal.release();
        await close();
      }
    });
  }
}
