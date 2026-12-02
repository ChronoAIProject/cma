import { expect, test } from '@playwright/test';

test.beforeEach(async ({ page }) => {
  await page.goto('/e2e/form-foundation.fixture.html');
});

test('Enter submits and resolver errors move focus to the first invalid field', async ({
  page,
}) => {
  const name = page.getByLabel('Name', { exact: true });
  const summary = page.getByLabel('Summary', { exact: true });
  await summary.press('Enter');
  await expect(name).toBeFocused();
  await expect(name).toHaveAttribute('aria-invalid', 'true');
  await name.fill('A draft');
  await name.press('Enter');
  await expect(summary).toBeFocused();
  await summary.fill('A summary');
  await summary.press('Enter');
  await expect(page.getByText('Submitted')).toBeVisible();
});

test('reopens the draft and keeps private values out of storage', async ({ page }) => {
  await page.getByLabel('Name', { exact: true }).fill('Restore this');
  await page.getByLabel('Private value').fill('Fixture-only value');
  await expect
    .poll(() =>
      page.evaluate(() => {
        const raw = sessionStorage.getItem('cma:drafts:user:fixture-owner') ?? '';
        return raw.includes('Restore this') && !raw.includes('Fixture-only value');
      }),
    )
    .toBe(true);
  const reloaded = page.waitForEvent('load');
  await page.evaluate(() => location.reload());
  await reloaded;
  await expect(page.getByLabel('Name', { exact: true })).toHaveValue('Restore this');
  await expect(page.getByLabel('Private value')).toHaveValue('');
});
