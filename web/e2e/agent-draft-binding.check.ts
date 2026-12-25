import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL ${theme}: a message that the browser cannot save is not sent and stays in the box`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    try {
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      const text = 'Keep this text until its message can be saved';
      const outgoing = page.locator('.message--user').filter({ hasText: text });
      const status = page.getByRole('region', { name: 'Message status' });
      const refusal = page.getByText('Nothing was sent, because this browser can’t save it.', {
        exact: true,
      });
      await field.fill(text);
      const saved = () =>
        page.evaluate(() => {
          const key = `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract'])}`;
          return sessionStorage.getItem(key);
        });
      await expect.poll(saved).not.toBeNull();
      const before = await saved();
      await page.evaluate(() => {
        const set = Storage.prototype.setItem;
        Storage.prototype.setItem = function (key, value) {
          if (key.includes(':messages:'))
            throw new DOMException('No space is left', 'QuotaExceededError');
          return set.call(this, key, value);
        };
        window.addEventListener(
          'restore-storage',
          () => {
            Storage.prototype.setItem = set;
          },
          { once: true },
        );
      });
      await send.click();
      await expect(refusal).toBeVisible();
      await expect(field).toHaveValue(text);
      await expect(outgoing).toHaveCount(0);
      await expect(status).toHaveCount(0);
      expect(fixture.writes).toEqual([]);
      expect(fixture.receiptReads).toEqual([]);
      expect(await saved()).toBe(before);
      await page.screenshot({
        path: info.outputPath(`not-saved-${theme}.png`),
        animations: 'disabled',
      });
      await page.evaluate(() => window.dispatchEvent(new Event('restore-storage')));
      await send.click();
      await expect.poll(() => fixture.writes.length).toBe(1);
      await expect(field).toHaveValue('');
      await expect(outgoing.getByText('Sent', { exact: true })).toBeVisible();
      await expect(refusal).toHaveCount(0);
      expect(fixture.writes[0]!.body).toMatchObject({ input: text });
      expect(await saved()).toBeNull();
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
