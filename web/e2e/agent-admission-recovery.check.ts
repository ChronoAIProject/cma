import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL: a rolled back Send recovers at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const attempts: { key?: string; body: unknown }[] = [];
      const input = 'Continue the original request.';
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        await page.route('**/api/v2/agents/agt_contract/responses', (route) => {
          const request = route.request();
          attempts.push({
            key: request.headers()['idempotency-key'],
            body: request.postDataJSON(),
          });
          if (attempts.length > 1) return route.fallback();
          return route.fulfill({
            status: 409,
            json: {
              error: {
                type: 'invalid_request_error',
                code: 'agent_command_admission_aborted',
                message: 'This admission attempt was rolled back.',
                param: null,
              },
            },
          });
        });

        await page.goto('/agents/agt_contract');
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const send = page.getByRole('button', { name: 'Send message', exact: true });
        const attach = page.getByRole('button', { name: 'Attach files', exact: true });
        const status = page.getByRole('region', { name: 'Message status' });
        const again = status.getByRole('button', { name: 'Try again', exact: true });
        await field.fill(input);
        await send.click();
        await expect(again).toBeEnabled();
        await expect(status.getByText('Awaiting confirmation', { exact: true })).toBeVisible();
        await expect(status.getByText(input, { exact: true })).toBeVisible();
        // The box is free for the next message.
        await expect(field).toHaveValue('');
        await expect(attach).toBeEnabled();
        expect(attempts).toHaveLength(1);
        expect(fixture.receiptReads).toHaveLength(1);
        await page.screenshot({
          path: info.outputPath('message-unconfirmed.png'),
          animations: 'disabled',
        });

        await again.click();
        await expect(status).toHaveCount(0);
        await expect(field).toHaveValue('');
        expect(attempts).toHaveLength(2);
        expect(attempts[0]?.key).toBeTruthy();
        expect(attempts[1]).toEqual(attempts[0]);
        expect(fixture.receiptReads).toHaveLength(2);
        for (const lookup of fixture.receiptReads) {
          expect(lookup).toEqual({
            ...attempts[0],
            path: '/api/v2/agents/agt_contract/responses/receipt',
          });
        }
        await expect(page.locator('.message--user').filter({ hasText: input })).toHaveCount(1);
        await expect(attach).toBeEnabled();
        await field.fill('Send a new follow-up.');
        await expect(send).toBeEnabled();
        await send.click();
        await expect.poll(() => attempts.length).toBe(3);
        expect(attempts[2]?.key).not.toBe(attempts[0]?.key);
        expect(fixture.errors).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
