import { expect, test } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL: dismiss empty expiries at ${width}px in ${theme} without moving the queue`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const queuedText = 'Review the sample totals';
      fixture.queued.enabled = true;
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
      );
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: theme });
      const opener = page.getByRole('button', { name: 'Edit queued message content' });
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      const dismiss = page.getByRole('button', { name: 'Dismiss', exact: true });
      const notice = page
        .getByText('Earlier message expired', { exact: true })
        .and(page.locator('span'));
      const expiredIds = ['cmd_earlier_1', 'cmd_earlier_2'];
      try {
        await fixture.route(page, baseURL!);
        for (const commandId of expiredIds) {
          await page.route(`**/api/v2/commands/${commandId}`, (route) => {
            const { receipt, ...status } = commandStatus(fixture.started);
            return route.fulfill({
              json: {
                ...status,
                receipt: { ...receipt, command_id: commandId, response_id: `resp_${commandId}` },
                status: 'failed',
                failure: 'queue_timeout',
                turn_sequence: null,
                observed_cursor: null,
                delivery: null,
              },
            });
          });
        }
        await page.goto('/agents/agt_contract');
        await composer.fill(queuedText);
        await page.getByRole('button', { name: 'Queue message', exact: true }).click();
        await expect(opener).toBeVisible();
        await page.evaluate((ids) => {
          const key = Object.keys(sessionStorage).find(
            (entry) => entry.includes(':queued-inputs:') && entry.endsWith(':managed'),
          );
          if (!key) throw new Error('Missing queue journal');
          const existing = JSON.parse(sessionStorage.getItem(key)!);
          sessionStorage.setItem(key, JSON.stringify([...existing, ...ids]));
        }, expiredIds);
        await page.reload();
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        await expect(dismiss).toBeVisible();
        await expect(opener).toBeVisible();
        await expect(opener).toHaveAttribute('aria-disabled', 'false');
        await expect(notice).toHaveCount(1);
        await expect(page.getByText('Previously submitted message')).toHaveCount(0);

        const row = await page.getByRole('article', { name: 'Queued message 1' }).boundingBox();
        const field = await composer.boundingBox();
        const message = await notice.boundingBox();
        const button = await dismiss.boundingBox();
        expect(message!.x + message!.width).toBeLessThan(button!.x);
        expect(
          Math.abs(message!.y + message!.height / 2 - button!.y - button!.height / 2),
        ).toBeLessThanOrEqual(1);
        await opener.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(dismiss).toBeFocused();
        await page.screenshot({
          path: info.outputPath(`expiry-${width}-${theme}.png`),
          animations: 'disabled',
        });

        await page.keyboard.press('Enter');
        await expect(dismiss).toHaveCount(0);
        await expect(composer).toBeFocused();
        expect(
          (await page.getByRole('article', { name: 'Queued message 1' }).boundingBox())?.y,
        ).toBe(row?.y);
        expect((await composer.boundingBox())?.y).toBe(field?.y);
        await page.screenshot({
          path: info.outputPath(`expiry-dismissed-${width}-${theme}.png`),
          animations: 'disabled',
        });
        await page.reload();
        await expect(opener.getByText(queuedText)).toBeVisible();
        await expect(dismiss).toHaveCount(0);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
