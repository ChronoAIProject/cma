import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

for (const theme of ['light', 'dark'] as const) {
  for (const [width, height] of [
    [390, 844],
    [1600, 900],
  ] as const) {
    test(`LOCAL account limits are readable at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const startup = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await startup.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      let reads = 0;
      await page.route('**/api/v1/account/quota', (route) => {
        expect(route.request().method()).toBe('GET');
        reads += 1;
        return route.fulfill({
          json: {
            sandboxes: { limit: 7, used: 7, available: 0, observed_at: '2026-01-01T10:00:00Z' },
            daily_model_budget: {
              status: 'active',
              limit_units: 1200,
              available_units: 0,
              reset_at: '2026-01-02T00:00:00Z',
            },
            request_rates: {
              default_per_minute: 75,
              create_per_minute: 8,
              input_per_minute: 55,
              response_input_tier: true,
            },
          },
        });
      });

      await page.goto('/usage');
      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const toggle = usage.getByRole('button', { name: 'Account limits' });
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      expect(reads).toBe(0);
      await toggle.focus();
      await page.keyboard.press('Enter');
      const quota = usage.getByRole('region', { name: 'Account limits' });
      await expect(quota.getByText('7 of 7 used')).toBeVisible();
      await expect(quota.getByText('Review your Sandboxes', { exact: false })).toBeVisible();
      await expect(quota.getByText('0 of 1,200 units available')).toBeVisible();
      await expect(quota.locator('time')).toHaveAttribute('datetime', '2026-01-02T00:00:00Z');
      await expect(quota.getByText('General requests', { exact: false })).toBeVisible();
      await expect(quota.getByText('Check your credits in NyxID.')).toBeVisible();
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      expect(reads).toBe(1);
      await quota.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('account-limits.png') });
      await toggle.click();
      await expect(quota).toHaveCount(0);
      expect(startup.writes).toEqual([]);
    });
  }
}
