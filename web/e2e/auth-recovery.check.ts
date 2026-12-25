import { expect } from '@playwright/test';
import { writeFile } from 'node:fs/promises';
import { ReplicaFixture } from './replica-recovery.fixture';
import { binding } from './agent-v2.fixture';
import {
  checkStop,
  input as message,
  recoverMessage,
  retryStop,
  send,
  stop as stopButton,
  stopping as stoppingButton,
  test,
} from './recovery-project';
import { LocalStartup } from './agent-startup-fixtures';
import { emulateHidden } from './fe-auth-reads.fixture';

for (const resource of ['sandbox', 'workspace'] as const) {
  test(`LOCAL protected ${resource} access recheck recovers without writes`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalStartup();
    fixture.sandbox = { ...fixture.sandbox, status: 'pausing' };
    fixture.workspace = { ...fixture.workspace, status: 'ready' };
    const routePath = resource === 'sandbox' ? '/sandboxes/sbx_route' : '/workspaces/wks_route';
    let unavailable = false;
    let refusals = 0;
    let firstRefusalAt: number | undefined;
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/resource-access/workspace/wks_route', (route) =>
      route.fulfill({
        json: {
          capabilities: ['view_details'],
          owner: { kind: 'person', is_current_person: true },
          revalidate_at: null,
          policy_revision: 1,
        },
      }),
    );
    await page.route(`**/api/v1${routePath}`, async (route) => {
      if (!unavailable) return route.fallback();
      firstRefusalAt ??= performance.now();
      refusals++;
      const beforeFloor = performance.now() < firstRefusalAt + 3000;
      return route.fulfill({
        status: 503,
        headers: { ...(beforeFloor ? { 'retry-after': '3' } : {}), 'cache-control': 'no-store' },
        contentType: 'application/problem+json',
        body: JSON.stringify({
          type: 'https://spec.chrono-ai.fun/cma/1.0/problems/identity-unavailable',
          title: 'Identity service temporarily unavailable',
          status: 503,
          detail: 'The identity service is temporarily unavailable. Please retry shortly.',
          code: 'identity_unavailable',
          retryable: true,
        }),
      });
    });
    await page.goto(routePath);
    await expect(page.locator('main h1')).toHaveText(fixture[resource].name);
    await emulateHidden(page, true);
    unavailable = true;
    await emulateHidden(page, false);
    await expect.poll(() => refusals, { timeout: 10_000 }).toBeGreaterThan(0);
    expect(fixture.writes).toEqual([]);
    const recheck = page.getByRole('button', {
      name: resource === 'sandbox' ? 'Retry environment check' : 'Check Workspace access',
    });
    await expect(recheck).toBeVisible();
    await expect(recheck).toBeDisabled();
    await recheck.press('Enter');
    await recheck.press('Enter');
    await expect(recheck).toBeEnabled({ timeout: 10_000 });
    const recoveredName = `Freshly verified ${resource}`;
    if (resource === 'sandbox') fixture.sandbox = { ...fixture.sandbox, name: recoveredName };
    else fixture.workspace = { ...fixture.workspace, name: recoveredName };
    unavailable = false;
    const [retryRead] = await Promise.all([
      page.waitForResponse(
        (response) =>
          response.request().method() === 'GET' &&
          new URL(response.url()).pathname === `/api/v1${routePath}` &&
          response.ok(),
        { timeout: 10_000 },
      ),
      recheck.press('Enter'),
    ]);
    expect(await retryRead.json()).toMatchObject({ name: recoveredName });
    await expect(page.locator('main h1')).toHaveText(recoveredName, { timeout: 10_000 });
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.unexpected).toEqual([]);
  });
}

for (const action of ['send', 'cancel'] as const) {
  for (const phase of ['before-submit', 'confirmation'] as const) {
    test(`LOCAL typed auth outage ${action} ${phase}`, async ({
      page,
      baseURL,
      automatic: enabled,
    }, info) => {
      const fixture = new ReplicaFixture();
      if (action === 'cancel') fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      let failedAt = 0;
      let faultPosts = -1;
      let faultActive = true;
      let authFailures = 0;
      try {
        await fixture.route(page, baseURL!);
        await page.goto('/agents/agt_contract');
        const input = message(page);
        const stop = stopButton(page);
        const stopping = stoppingButton(page);
        const recoverStop = phase === 'confirmation' ? checkStop(page) : retryStop(page);
        const recover = action === 'send' ? recoverMessage(page) : recoverStop;
        const bubble = page.locator('.message--user');
        await expect(input).toBeVisible();
        await expect.poll(() => fixture.streams.size).toBe(1);
        if (action === 'send') await input.fill('Auth recovery request');
        else await expect(stop).toBeEnabled();
        await page.route('**/auth/session', async (route) => {
          // A background read must not consume a single injected error before
          // the mutation's independent identity lane reaches the same outage.
          if (
            faultActive &&
            (phase === 'before-submit' || fixture.writes.length > 0) &&
            (!failedAt || performance.now() - failedAt < 500)
          ) {
            if (!failedAt) {
              failedAt = performance.now();
              faultPosts = fixture.writes.length;
            }
            authFailures += 1;
            return route.fulfill({
              status: 503,
              headers: { 'retry-after': '1', 'cache-control': 'no-store' },
              json: {
                type: 'about:blank',
                status: 503,
                code: 'identity_unavailable',
                retryable: true,
              },
            });
          }
          return route.fallback();
        });
        const submit = () => (action === 'send' ? send(page) : stop).click();
        await submit();
        await expect.poll(() => failedAt).toBeGreaterThan(0);
        expect(faultPosts).toBe(phase === 'confirmation' ? 1 : 0);
        if (action === 'send' && phase === 'before-submit') {
          // The reason stands at the message, and its text is in the box again.
          const status = page.getByRole('region', { name: 'Message status', exact: true });
          await expect(status).toContainText('Not sent');
          await expect(status).toContainText(
            'CMA had a problem on its side. Try again in a moment.',
          );
          await expect(input).toHaveValue('Auth recovery request');
          faultActive = false;
          // Only the person sends it again, and not before the account can be checked.
          await expect(send(page)).toBeDisabled();
          await expect.poll(() => performance.now()).toBeGreaterThanOrEqual(failedAt + 3200);
          expect(fixture.writes).toHaveLength(0);
          await expect(bubble).toHaveCount(0);
          await submit();
        } else if (action === 'send') {
          // The server has taken it. What the page cannot read after that is no news about it.
          await expect(bubble).toContainText('Sent');
          await expect.poll(() => performance.now()).toBeGreaterThanOrEqual(failedAt + 3200);
          faultActive = false;
          expect(fixture.receiptReads).toHaveLength(0);
        } else if (!enabled) {
          // A Stop keeps its own status beside its recovery button, whether or not it was sent.
          const pendingStop = page
            .getByRole('status')
            .filter({ hasText: 'The reply is still running.' });
          await expect(pendingStop).toBeVisible();
          // The same button must not offer a second Stop during the wait.
          await expect(stop).toBeDisabled();
          expect(fixture.writes.length).toBe(faultPosts);
          faultActive = false;
          // It waits exactly as long as the server said.
          await expect.poll(() => performance.now()).toBeGreaterThanOrEqual(failedAt + 1000);
          expect(fixture.writes).toHaveLength(faultPosts);
          expect(fixture.effects.size).toBe(faultPosts);
          expect(fixture.controlLookups).toHaveLength(0);
          await expect(recover).toBeEnabled();
          await recover.click();
        }
        if (action === 'send') {
          await expect(bubble).toHaveCount(1);
          await expect(bubble).toContainText('Sent');
        } else {
          await expect
            .poll(() => fixture.base.reads.includes('/api/v2/commands/cmd_control'))
            .toBe(true);
          // The Stop is accepted, and the response has not ended yet.
          await expect(stopping).toBeDisabled();
        }
        await expect(recover).toHaveCount(0);
        const recoveredAt = performance.now();
        if (enabled) expect(recoveredAt - failedAt).toBeGreaterThanOrEqual(1000);
        expect(recoveredAt - failedAt).toBeLessThan(10_000);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.effects.size).toBe(1);
        if (action === 'cancel') {
          fixture.append({ type: 'turn_cancelled', turn_sequence: 1 });
          await expect(stopping).toHaveCount(0);
          await expect(stop).toHaveCount(0);
        }
        expect(fixture.errors).toEqual([]);
        expect(fixture.base.errors).toEqual([]);
        await writeFile(
          info.outputPath('auth-recovery.json'),
          JSON.stringify(
            {
              source: process.env.CMA_RECOVERY_SOURCE ?? 'unspecified',
              enabled,
              action,
              phase,
              scope: 'compiled Chrome loopback auth/Agent HTTP fixtures, not production',
              recoveryMs: recoveredAt - failedAt,
              postsBeforeFault: faultPosts,
              posts: fixture.writes.length,
              effects: fixture.effects.size,
              authFailures,
            },
            null,
            2,
          ),
        );
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const status of [401, 403]) {
  test(`LOCAL auth HTTP ${status} cannot authorize mutation despite retry metadata`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new ReplicaFixture();
    try {
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect(message(page)).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await message(page).fill('Refused request');
      await page.route('**/auth/session', (route) =>
        route.fulfill({ status, json: { authenticated: false, retryable: true } }),
      );
      await send(page).click();
      await expect(
        page.getByText('Your sign-in changed. Open the Agent again to continue.'),
      ).toBeVisible();
      expect(fixture.writes).toHaveLength(0);
      expect(fixture.effects.size).toBe(0);
    } finally {
      await fixture.close(page);
    }
  });
}
