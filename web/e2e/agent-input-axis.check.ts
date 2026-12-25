import { expect, test } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(`LOCAL ${colorScheme} Agent input axis`, () => {
    test('input cards align with the Composer and have equal spacing', async ({
      page,
      baseURL,
    }, info) => {
      if (!baseURL) throw new Error('Agent input axis check requires a loopback preview');
      const fixture = new LocalAgentV2();
      const status = commandStatus(fixture.started);
      const now = Date.now();
      try {
        await page.addInitScript(
          (theme) => localStorage.setItem('cma:appearance', theme),
          colorScheme,
        );
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await fixture.route(page, baseURL);
        await page.route('**/api/v1/account/sandbox-standing*', (route) =>
          route.fulfill({
            json: {
              enabled: true,
              standing: {
                schema_version: 1,
                owner_ref: {
                  issuer: 'https://identity.example',
                  subject: fixture.owner,
                  kind: 'user',
                },
                account_ref: 'fixture-account',
                service_id: 'cma-sandbox',
                standing_revision: '1',
                policy_version: 'fixture-policy',
                funding_state: 'grace',
                reason_code: 'within_negative_buffer',
                observed_at_ms: String(now),
                valid_until_ms: String(now + 120_000),
                allowed_actions: [
                  'read_history',
                  'download_files',
                  'delete_sandbox',
                  'top_up',
                  'create_sandbox',
                  'resume_sandbox',
                  'new_conversation',
                  'continue_compute',
                ],
                usage_watermark: 'fixture-cursor',
                top_up_url: 'https://identity.example/billing/top-up',
              },
            },
          }),
        );
        await page.route('**/api/v2/commands/cmd_1', (route) =>
          route.fulfill({
            json: {
              ...status,
              observed_cursor: null,
              delivery: 'dispatch_fenced',
              review_required: true,
            },
          }),
        );
        await page.route('**/api/v2/agents/agt_contract/queued-inputs', (route) =>
          route.fulfill({
            json: {
              object: 'cma.agent.queued_inputs',
              agent_id: 'agt_contract',
              data: [
                {
                  response: {
                    ...status,
                    receipt: {
                      ...status.receipt,
                      command_id: 'cmd_2',
                      response_id: 'resp_2',
                      agent_order: 2,
                    },
                    status: 'queued',
                    turn_sequence: null,
                    observed_cursor: null,
                    delivery: null,
                  },
                  command_revision: 7,
                  text: 'Review the final draft',
                  editable: true,
                },
              ],
              next_after: null,
            },
          }),
        );

        await page.goto('/agents/agt_contract');
        await page
          .getByRole('textbox', { name: 'Message', exact: true })
          .fill('Summarize the results');
        await page.getByRole('button', { name: 'Send message', exact: true }).click();
        const input = page.locator('.agent-surface__input');
        const outcome = input.getByRole('region', { name: 'Message status' });
        const refresh = outcome.getByRole('button', { name: 'Refresh status', exact: true });
        await expect(outcome).toContainText('Needs review');
        await expect(input.getByRole('region', { name: 'Queued messages' })).toContainText(
          'Review the final draft',
        );
        await expect(
          input.getByText('Your balance is slightly negative.', { exact: false }),
        ).toBeVisible();
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          colorScheme === 'dark' ? 1 : 0,
        );

        for (const viewport of [
          { width: 1440, height: 900 },
          { width: 390, height: 844 },
          { width: 1920, height: 900 },
        ]) {
          await page.setViewportSize(viewport);
          const label = `${colorScheme}-${viewport.width}x${viewport.height}`;
          await page.screenshot({ path: info.outputPath(`${label}.png`), animations: 'disabled' });
          const dimensions = await input.evaluate((stack) => {
            const box = stack.querySelector('.agent-composer__box');
            if (!box) throw new Error('Composer box is missing');
            const edges = (element: Element) => {
              const { left, right, top, bottom } = element.getBoundingClientRect();
              return { left, right, top, bottom };
            };
            return {
              stack: edges(stack),
              stackWidth: stack.clientWidth,
              composer: edges(box),
              siblings: Array.from(stack.children)
                .filter((child) => !child.classList.contains('agent-composer'))
                .map((child) => ({ name: child.className, ...edges(child) })),
            };
          });
          await info.attach(`geometry-${label}`, {
            body: JSON.stringify(dimensions),
            contentType: 'application/json',
          });
          const { composer, stack, stackWidth, siblings } = dimensions;
          const [funding, status, queue] = siblings;
          if (!funding || !status || !queue) throw new Error('Expected all three input siblings');
          const gaps = [
            status.top - funding.bottom,
            queue.top - status.bottom,
            composer.top - queue.bottom,
          ];
          expect.soft(gaps, `${label} adjacent card gaps`).toEqual([8, 8, 8]);
          await expect(refresh).toBeInViewport({ ratio: 1 });
          const shared = `${label} shared Refresh status button`;
          await expect.soft(refresh, shared).toHaveCSS('height', '32px', { timeout: 500 });
          await expect.soft(refresh, shared).toHaveCSS('border-top-width', '1px', { timeout: 500 });
          const gutter = Math.max(24, (stackWidth - 768) / 2);
          expect
            .soft(composer.left - stack.left, `${label} Composer left gutter`)
            .toBeCloseTo(gutter, 0);
          expect
            .soft(stack.left + stackWidth - composer.right, `${label} Composer right gutter`)
            .toBeCloseTo(gutter, 0);
          expect(siblings).toHaveLength(3);
          for (const { name, left, right } of siblings) {
            expect.soft(left, `${label} ${name} left edge`).toBeCloseTo(composer.left, 0);
            expect.soft(right, `${label} ${name} right edge`).toBeCloseTo(composer.right, 0);
          }
        }
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  });
}
