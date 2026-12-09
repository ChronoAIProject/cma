import { test, expect } from '@playwright/test';
import { setupUsageRedesign } from './redesign-usage.fixture';

test.use({ locale: 'en-US', timezoneId: 'UTC' });

const rangeError =
  'From must be earlier than To. Choose a range of up to 30 days, ending no later than now.';
const correctedFrom = '2020-03-02T00:00';
const rangeTo = '2020-03-02T12:00';

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`LOCAL Usage links custom date errors to the keyboard correction at ${width}px in ${theme}`, async ({
      page,
      baseURL,
      browserName,
    }, info) => {
      const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, { theme });
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.goto('/usage');

      const dialog = page.getByRole('dialog', { name: 'Your usage' });
      const form = dialog.getByRole('form', { name: 'Usage filters' });
      await expect(
        dialog.getByRole('button', { name: 'Example environment', exact: true }),
      ).toBeVisible();
      expect(metrics.creates).toHaveLength(1);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await form.getByRole('button', { name: 'Usage time range' }).press('Enter');
      await page
        .getByRole('option', { name: 'Custom (up to 30 days)', exact: true })
        .press('Enter');

      const from = form.getByLabel('Usage range from');
      const to = form.getByLabel('Usage range to');
      const apply = form.getByRole('button', { name: 'Apply usage filters' });
      const tabToApply = async () => {
        // Native date controls can expose several Tab stops for their segments.
        for (let index = 0; index < 24; index++) {
          if (await apply.evaluate((button) => document.activeElement === button)) return;
          await page.keyboard.press('Tab');
        }
        await expect(apply).toBeFocused();
      };

      await from.fill('2020-03-03T00:00');
      await to.fill(rangeTo);
      await tabToApply();
      await page.keyboard.press('Enter');
      await expect(from).toBeFocused();
      await expect(form.getByRole('alert')).toHaveText(rangeError);
      for (const date of [from, to]) {
        await expect(date).toHaveAttribute('aria-invalid', 'true');
        await expect(date).toHaveAccessibleDescription(rangeError);
      }
      if (browserName === 'chromium') {
        const cdp = await page.context().newCDPSession(page);
        try {
          const { root } = await cdp.send('DOM.getDocument');
          const { nodeIds } = await cdp.send('DOM.querySelectorAll', {
            nodeId: root.nodeId,
            selector: '.usage-metric-filters input[type="datetime-local"]',
          });
          expect(nodeIds).toHaveLength(2);
          for (const nodeId of nodeIds) {
            const { nodes } = await cdp.send('Accessibility.getPartialAXTree', {
              nodeId,
              fetchRelatives: false,
            });
            expect(nodes[0]?.description?.value).toBe(rangeError);
            expect(nodes[0]?.properties).toContainEqual(
              expect.objectContaining({
                name: 'invalid',
                value: expect.objectContaining({ value: 'true' }),
              }),
            );
          }
        } finally {
          await cdp.detach();
        }
      }
      expect(metrics.creates).toHaveLength(1);
      const body = dialog.locator('.modal__body');
      expect(
        await body.evaluate((node) => node.scrollWidth - node.clientWidth),
      ).toBeLessThanOrEqual(1);
      if (width === 390) {
        const formWidth = (await form.boundingBox())!.width;
        for (const date of [from, to])
          expect((await date.boundingBox())!.width).toBeGreaterThan(formWidth * 0.75);
      }
      await form.screenshot({ path: info.outputPath('invalid-range.png'), animations: 'disabled' });

      // The focused segment of a native date input can differ across platforms.
      await from.fill(correctedFrom);
      await expect(from).toHaveValue(correctedFrom);
      await expect(form.getByRole('alert')).toHaveCount(0);
      for (const date of [from, to]) {
        await expect(date).not.toHaveAttribute('aria-invalid');
        await expect(date).not.toHaveAccessibleDescription(rangeError);
      }
      await tabToApply();
      await page.keyboard.press('Enter');
      await expect
        .poll(() => metrics.creates.at(-1)?.input)
        .toMatchObject({
          from: Date.parse(`${correctedFrom}Z`) / 1000,
          to: Date.parse(`${rangeTo}Z`) / 1000,
        });
      await expect(form.getByRole('alert')).toHaveCount(0);
      expect(boundary.errors).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

test.describe('daylight-saving transition', () => {
  test.use({ timezoneId: 'Europe/London' });

  test('keeps a skipped local boundary visible until corrected', async ({ page, baseURL }) => {
    const { metrics } = await setupUsageRedesign(page, baseURL!);
    await page.goto('/usage');

    const form = page.getByRole('form', { name: 'Usage filters' });
    await expect.poll(() => metrics.creates.length).toBe(1);
    await form.getByRole('button', { name: 'Usage time range' }).click();
    await page.getByRole('option', { name: 'Custom (up to 30 days)', exact: true }).click();

    const from = form.getByLabel('Usage range from');
    const to = form.getByLabel('Usage range to');
    const apply = form.getByRole('button', { name: 'Apply usage filters' });
    await to.fill('2026-03-29T04:00');
    await from.fill('2026-03-29T01:30');

    await expect(from).toHaveValue('2026-03-29T01:30');
    await expect(from).toHaveAttribute('aria-invalid', 'true');
    await expect(from).toHaveAccessibleDescription(/does not exist in your time zone/i);
    await expect(to).not.toHaveAttribute('aria-invalid');
    await apply.click();
    await expect(from).toBeFocused();
    expect(metrics.creates).toHaveLength(1);

    await from.fill('2026-03-29T02:30');
    await expect(from).not.toHaveAttribute('aria-invalid');
    await expect(to).toHaveValue('2026-03-29T04:00');
    await apply.click();
    await expect
      .poll(() => metrics.creates.at(-1)?.input)
      .toMatchObject({
        from: Date.parse('2026-03-29T01:30Z') / 1000,
        to: Date.parse('2026-03-29T03:00Z') / 1000,
      });
  });
});
