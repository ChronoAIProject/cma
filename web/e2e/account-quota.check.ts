import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const limits = {
  sandbox_creation_services: ['service-a', 'service-b'],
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
};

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
        return route.fulfill({ json: limits });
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
      await expect(quota.getByText(/credits|NyxID/i)).toHaveCount(0);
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

test('LOCAL account limits preserve Retry focus and load fresh limits after reopening Usage', async ({
  page,
  baseURL,
}, info) => {
  const startup = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await page.setViewportSize({ width: 1600, height: 900 });
  await startup.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page);

  let finishRetry!: () => void;
  const retryResponse = new Promise<void>((resolve) => {
    finishRetry = resolve;
  });
  let finishReopen!: () => void;
  const reopenResponse = new Promise<void>((resolve) => {
    finishReopen = resolve;
  });
  let reads = 0;
  await page.route('**/api/v1/account/quota', async (route) => {
    switch (++reads) {
      case 1:
        await route.fulfill({ status: 503, json: { code: 'store_failed' } });
        return;
      case 2:
        await retryResponse;
        await route.fulfill({ json: limits });
        return;
      case 3:
        await reopenResponse;
        await route.fulfill({
          json: { ...limits, sandboxes: { ...limits.sandboxes, used: 6, available: 1 } },
        });
        return;
      default:
        throw new Error('Unexpected account limits read');
    }
  });

  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage).toBeVisible();
  // Seed the same-document background entry used by Usage navigation.
  await page.evaluate(() => {
    window.history.replaceState(null, '', '/agent-manager');
    window.history.pushState({ usageBackground: '/agent-manager' }, '', '/usage');
  });
  const disclosure = usage.getByRole('button', { name: 'Account limits' });
  await disclosure.press('Enter');
  const quota = usage.getByRole('region', { name: 'Account limits' });
  const retry = quota.getByRole('button', { name: 'Retry' });
  await expect(quota.getByRole('status')).toHaveText('Account limits are temporarily unavailable.');
  await retry.press('Enter');
  await expect(retry).toBeFocused();
  await expect(retry).toHaveAttribute('aria-disabled', 'true');
  await expect(quota.getByRole('status')).toHaveText('Retrying account limits…');
  await page.keyboard.press('Enter');
  await expect.poll(() => reads).toBe(2);
  await page.screenshot({ path: info.outputPath('retry-focus.png') });
  finishRetry();
  await expect(quota.getByText('7 of 7 used')).toBeVisible();
  await expect(disclosure).toBeFocused();
  await expect(quota.getByRole('status')).toHaveText('Account limits updated.');

  await page.keyboard.press('Escape');
  await expect(usage).toBeHidden();
  await expect(page).toHaveURL(/\/agent-manager$/);
  await page.goForward();
  await expect(page).toHaveURL(/\/usage$/);
  await expect.poll(() => reads).toBe(3);
  await expect(quota.getByRole('status')).toHaveText('Loading account limits…');
  await expect(quota.getByText('7 of 7 used')).toHaveCount(0);
  await page.screenshot({ path: info.outputPath('reopen-loading.png') });
  finishReopen();
  await expect(quota.getByText('6 of 7 used')).toBeVisible();
  expect(startup.writes).toEqual([]);
});
