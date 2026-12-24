import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL ${theme}: a message whose Sandbox failed during the checks is not sent and its text is back in the box`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.boundary.sandbox = {
      ...fixture.boundary.sandbox,
      status: 'paused',
      lifecycle: { pause: { allowed: false, reason: 'not_active' }, revive: { allowed: true } },
    };
    const paused = structuredClone(fixture.boundary.sandbox);
    const writes: { key: string; body: unknown }[] = [];
    let holdCheck = false;
    let checking = false;
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/auth/connections/check', async (route) => {
        if (holdCheck) {
          checking = true;
          await pending;
        }
        await route.fallback();
      });
      await page.route('**/api/v2/agents/agt_contract/responses', async (route) => {
        const request = route.request();
        writes.push({ key: request.headers()['idempotency-key']!, body: request.postDataJSON() });
        if (writes.length === 1) return route.fallback();
        await route.fulfill({
          status: 200,
          headers: {
            'content-type': 'text/event-stream',
            'x-cma-response-id': 'resp_2',
            'x-cma-command-id': 'cmd_2',
          },
          body: ': accepted\n\n',
        });
      });
      await page.route('**/api/v2/commands/cmd_2', (route) => {
        const original = commandStatus(fixture.started);
        return route.fulfill({
          json: {
            ...original,
            receipt: {
              ...original.receipt,
              command_id: 'cmd_2',
              response_id: 'resp_2',
              agent_order: 2,
            },
          },
        });
      });
      await page.goto('/agents/agt_contract');
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      const earlierText = 'Earlier accepted message';
      const earlier = page.locator('.message--user').filter({ hasText: earlierText });
      await field.fill(earlierText);
      await send.click();
      await expect(field).toHaveValue('');
      await expect.poll(() => writes.length).toBe(1);
      await expect(earlier.getByText('Sent', { exact: true })).toBeVisible();
      const text = 'Send after checking connections';
      const outgoing = page.locator('.message--user').filter({ hasText: text });
      const status = page.getByRole('region', { name: 'Message status' });
      await field.fill(text);
      await page.evaluate(() => window.dispatchEvent(new Event('blur')));
      holdCheck = true;
      await send.click();
      await expect.poll(() => checking).toBe(true);
      await expect(field).toHaveValue(text);
      await expect(send).toHaveAttribute('aria-busy', 'true');
      await expect(outgoing).toHaveCount(0);
      expect(writes).toHaveLength(1);

      fixture.boundary.sandbox = { ...paused, status: 'failed' };
      const sandboxCheck = page.waitForResponse(
        (response) =>
          response.request().method() === 'GET' &&
          new URL(response.url()).pathname === `/api/v1/sandboxes/${paused.id}`,
      );
      holdCheck = false;
      release();
      const failedSandbox = await sandboxCheck;
      expect(failedSandbox.ok()).toBe(true);
      expect(await failedSandbox.json()).toMatchObject({ status: 'failed' });
      await expect(
        page
          .locator('.agent-composer')
          .getByText('This Sandbox is unavailable. Messages cannot be sent.', {
            exact: true,
          }),
      ).toBeVisible();
      await expect(status.getByText('Not sent', { exact: true })).toBeVisible();
      await expect(outgoing).toHaveCount(0);
      await expect(field).toHaveValue(text);
      expect(writes).toHaveLength(1);
      expect(fixture.receiptReads).toHaveLength(0);
      await page.screenshot({
        path: info.outputPath(`deferred-not-sent-${theme}.png`),
        animations: 'disabled',
      });

      fixture.boundary.sandbox = paused;
      // An idle Sandbox observation must be stale before foreground return revalidates it.
      await page.clock.setFixedTime(new Date(Date.now() + 65_000));
      await page.evaluate(() => {
        Object.defineProperty(document, 'hidden', { configurable: true, value: true });
        Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' });
        document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
        Reflect.deleteProperty(document, 'hidden');
        Reflect.deleteProperty(document, 'visibilityState');
        document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
      });
      await expect(send).toBeEnabled();
      expect(writes).toHaveLength(1);
      await send.click();
      await expect.poll(() => writes.length).toBe(2);
      await expect(field).toHaveValue('');
      await expect(status).toHaveCount(0);
      await expect(outgoing).toHaveCount(1);
      await expect(outgoing).toContainText('Sent');
      expect(writes[1]!.key).not.toBe(writes[0]!.key);
      expect(writes[1]!.body).toMatchObject({ input: text });
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_2', command_id: 'cmd_2', turn_sequence: 1 },
      );
      fixture.append({ type: 'message', role: 'user', content: text });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(outgoing).toHaveCount(1);
      await expect(outgoing.getByText('Sent', { exact: true })).toHaveCount(0);
      expect(writes).toHaveLength(2);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      release();
      await fixture.close(page);
    }
  });
}
