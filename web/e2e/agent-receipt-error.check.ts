import { expect, test, type Locator } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { commandStatus } from './agent-v2-command.fixture';

/** Notes after each painted frame how far the conversation is away from its end. */
const watchEnd = (scroller: Locator) =>
  scroller.evaluateHandle((element) => {
    const distances: number[] = [];
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => {
      distances.push(element.scrollHeight - element.scrollTop - element.clientHeight);
      next();
    };
    const next = () => requestAnimationFrame(() => port2.postMessage(undefined));
    next();
    return distances;
  });

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL ${theme}: a message whose answer was lost is looked up once and found`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.append({
      type: 'message',
      role: 'assistant',
      content: 'An earlier answer.\n\n'.repeat(40),
    });
    const writes: { key: string | undefined; body: unknown }[] = [];
    const lookups: typeof writes = [];
    let release!: () => void;
    const receipt = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/api/v2/agents/agt_contract/responses', async (route) => {
        const request = route.request();
        writes.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
        await route.abort('connectionfailed');
      });
      await page.route('**/api/v2/agents/agt_contract/responses/receipt', async (route) => {
        const request = route.request();
        lookups.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
        await receipt;
        await route.fulfill({ json: commandStatus(fixture.started) });
      });
      await page.goto('/agents/agt_contract');
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      const text = 'Keep this exact request';
      const message = page.locator('.message--user').filter({ hasText: text });
      const status = page.getByRole('region', { name: 'Message status' });
      const scroller = page.locator('.agent-surface__conversation');
      await expect
        .poll(() => scroller.evaluate((element) => element.scrollHeight - element.clientHeight))
        .toBeGreaterThan(200);
      await field.fill(text);
      await send.click();
      await expect(status).toContainText('Checking whether your message arrived…');
      await expect(status).toContainText(text);
      await expect.poll(() => lookups.length).toBe(1);
      await expect(field).toHaveValue('');
      expect(writes).toHaveLength(1);
      expect(writes[0]!.key).toBeTruthy();
      expect(lookups).toEqual(writes);
      await page.screenshot({
        path: info.outputPath(`receipt-checking-${theme}.png`),
        animations: 'disabled',
      });
      const distances = await watchEnd(scroller);
      release();
      await expect(status).toHaveCount(0);
      await expect(message).toHaveCount(1);
      await expect(message).toContainText('Sent');
      // The message goes from its card back into the conversation, which stays at its end meanwhile.
      await expect(message).toBeInViewport({ ratio: 1 });
      await expect.poll(() => distances.evaluate((seen) => seen.length)).toBeGreaterThan(20);
      expect(Math.max(...(await distances.jsonValue()))).toBeLessThanOrEqual(1);
      expect(writes).toHaveLength(1);
      expect(lookups).toEqual(writes);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
      await page.screenshot({
        path: info.outputPath(`receipt-accepted-${theme}.png`),
        animations: 'disabled',
      });
    } finally {
      release();
      await fixture.close(page);
    }
  });
}
