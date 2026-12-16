import { test, expect, type Page } from '@playwright/test';
import { writeFile } from 'node:fs/promises';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { StartupDiagnostics } from './startup-diagnostics';

async function openPollingAgent(page: Page, diagnostics: StartupDiagnostics) {
  diagnostics.mark('navigation-started');
  // Polling needs the initial snapshot because this older server has no live head.
  const [snapshot] = await Promise.all([
    page.waitForResponse(
      (response) =>
        response.request().method() === 'GET' &&
        new URL(response.url()).pathname === '/api/v2/agents/agt_contract/events/snapshot',
    ),
    page.goto('/agents/agt_contract'),
  ]);
  expect(snapshot.ok()).toBe(true);
  expect(await snapshot.finished()).toBeNull();
  diagnostics.mark('initial-snapshot-received');
  diagnostics.mark('textbox-assertion-started');
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
  diagnostics.mark('textbox-enabled');
}

test('LOCAL queue discovery resumes after an older server returns 404', async ({
  page,
  baseURL,
}, info) => {
  const fixture = new LocalAgentV2();
  // Model SSE keepalives while the queue response and the quiet tail stay open.
  fixture.streamKeepAliveMs = 250;
  const diagnostics = new StartupDiagnostics(page);
  fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
  let releaseFirstList!: () => void;
  const firstListHeld = new Promise<void>((resolve) => {
    releaseFirstList = resolve;
  });
  const readTimes: number[] = [];
  let refusedAt = 0;
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/api/v2/agents/agt_contract/queued-inputs', async (route) => {
      readTimes.push(performance.now());
      if (readTimes.length === 1) {
        await firstListHeld;
        refusedAt = performance.now();
        return route.fulfill({
          status: 404,
          json: {
            error: {
              type: 'invalid_request_error',
              code: 'not_found',
              message: 'Feature unavailable',
              param: null,
            },
          },
        });
      }
      return route.fulfill({
        json: {
          object: 'cma.agent.queued_inputs',
          agent_id: 'agt_contract',
          data: [],
          next_after: null,
        },
      });
    });
    await openPollingAgent(page, diagnostics);
    await expect.poll(() => readTimes.length).toBe(1);
    fixture.append({
      type: 'message',
      role: 'user',
      content: 'Recorded queue discovery hint',
    });
    await expect(page.getByText('Recorded queue discovery hint', { exact: true })).toBeVisible();
    releaseFirstList();
    await expect.poll(() => readTimes.length).toBe(2);
    expect(readTimes[1]! - refusedAt).toBeGreaterThanOrEqual(2_000);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.boundary.unexpected).toEqual([]);
    await info.attach('compatibility-recovery', {
      body: JSON.stringify({ reads: readTimes.length, retryAfterMs: readTimes[1]! - refusedAt }),
      contentType: 'application/json',
    });
  } catch (error) {
    await diagnostics.capture(info, {
      queueReads: readTimes.length,
      reads: fixture.reads,
      errors: fixture.errors,
      boundaryErrors: fixture.boundary.errors,
      unexpected: fixture.boundary.unexpected,
    });
    throw error;
  } finally {
    releaseFirstList();
    diagnostics.dispose();
    await fixture.close(page);
  }
});

for (const fail of [false, true]) {
  test(`LOCAL stream hints preserve queue ${fail ? 'failure backoff' : 'polling bounds'}`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    const diagnostics = new StartupDiagnostics(page);
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    let busy = fail;
    let reads = 0;
    const failures: string[] = [];
    page.on('requestfailed', (request) =>
      failures.push(`${new URL(request.url()).pathname}: ${request.failure()?.errorText}`),
    );
    page.on('console', (message) => {
      if (message.type() === 'error') failures.push(message.text());
    });
    let stream: ReturnType<typeof setInterval> | undefined;
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/queued-inputs', (route) => {
        reads += 1;
        return route.fulfill(
          busy
            ? {
                status: 503,
                json: {
                  error: {
                    type: 'server_error',
                    code: 'unavailable',
                    message: 'Temporarily unavailable',
                    param: null,
                  },
                },
              }
            : {
                json: {
                  object: 'cma.agent.queued_inputs',
                  agent_id: 'agt_contract',
                  data: [],
                  next_after: null,
                },
              },
        );
      });
      await openPollingAgent(page, diagnostics);
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect.poll(() => reads).toBeGreaterThan(0);
      let tokens = 0;
      stream = setInterval(
        () =>
          fixture.append({
            type: 'usage',
            input_tokens: 1,
            output_tokens: ++tokens,
            context_used: tokens + 1,
            context_window: 100000,
          }),
        200,
      );
      await page.waitForTimeout(7000);
      expect(reads).toBeGreaterThanOrEqual(fail ? 3 : 1);
      expect(reads).toBeLessThanOrEqual(fail ? 3 : 2);
      if (fail) {
        const queueWarning = page.locator('.queued-messages__error').filter({
          has: page.getByRole('button', { name: 'Refresh queue', exact: true }),
        });
        await expect(
          queueWarning.getByText(
            'The message queue could not be refreshed. Your messages are retained.',
            {
              exact: true,
            },
          ),
        ).toBeVisible();
        busy = false;
        await expect(queueWarning).toHaveCount(0, { timeout: 10000 });
      }
      await info.attach('queue-observations', {
        body: JSON.stringify({ initialFailure: fail, reads, events: tokens }),
        contentType: 'application/json',
      });
      expect(fixture.writes).toEqual([]);
      expect(fixture.errors).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
    } catch (error) {
      await diagnostics.capture(info, {
        queueReads: reads,
        reads: fixture.reads,
        errors: fixture.errors,
        boundaryErrors: fixture.boundary.errors,
        unexpected: fixture.boundary.unexpected,
      });
      throw error;
    } finally {
      diagnostics.dispose();
      const path = info.outputPath('boundary.json');
      await writeFile(
        path,
        JSON.stringify({ failures, reads: fixture.reads, errors: fixture.errors }),
      );
      await info.attach('boundary-failures', { path, contentType: 'application/json' });
      clearInterval(stream);
      await fixture.close(page);
    }
  });
}
