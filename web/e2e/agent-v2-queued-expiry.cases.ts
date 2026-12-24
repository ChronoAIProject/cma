import { expect, test } from '@playwright/test';
import { commandStatus } from './agent-v2-command.fixture';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL: dismiss expired messages at ${width}px in ${theme} without moving the queue`, async ({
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
      const status = page.getByRole('region', { name: 'Message status' });
      const notices = status.getByRole('article');
      const dismiss = notices.getByRole('button', { name: 'Dismiss', exact: true });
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
          const key = Object.keys(sessionStorage).find((entry) => entry.includes(':messages:'));
          if (!key) throw new Error('Missing record of the messages');
          const record = JSON.parse(sessionStorage.getItem(key)!);
          const earlier = ids.map((commandId) => ({
            id: commandId,
            text: `Earlier message ${commandId.at(-1)}`,
            delivery: { phase: 'accepted', commandId },
          }));
          record.messages.unshift(...earlier);
          sessionStorage.setItem(key, JSON.stringify(record));
        }, expiredIds);
        await page.reload();
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        await expect(notices).toHaveCount(2);
        await expect(notices.getByText('Expired before starting', { exact: true })).toHaveCount(2);
        await expect(opener).toBeVisible();
        await expect(opener).toHaveAttribute('aria-disabled', 'false');

        const row = await page.getByRole('article', { name: 'Queued message 1' }).boundingBox();
        const field = await composer.boundingBox();
        await opener.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(dismiss.last()).toBeFocused();
        await page.screenshot({
          path: info.outputPath(`expiry-${width}-${theme}.png`),
          animations: 'disabled',
        });

        await page.keyboard.press('Enter');
        // The focus goes to the message that is left, so that nobody loses the place.
        await expect(notices).toHaveCount(1);
        await expect(notices).toBeFocused();
        await dismiss.click();
        await expect(status).toHaveCount(0);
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
        await expect(status).toHaveCount(0);
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
