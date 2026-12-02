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

test('keeps navigation confirmation for the first draft after discarding the second', async ({
  page,
}) => {
  await page.goto('/e2e/form-foundation.fixture.html?two-forms');
  const first = page.getByRole('region', { name: 'First draft' });
  const second = page.getByRole('region', { name: 'Second draft' });
  await first.getByLabel('Name', { exact: true }).fill('First unsent edit');
  await second.getByLabel('Name', { exact: true }).fill('Second unsent edit');
  await second.getByRole('button', { name: 'Discard' }).click();
  await first.getByRole('button', { name: 'Navigate' }).click();
  const prompt = page.getByRole('dialog', { name: 'Leave without saving?' });
  await expect(prompt).toHaveCount(1);
  await prompt.getByRole('button', { name: 'Stay' }).click();
  await expect(first.getByLabel('Name', { exact: true })).toHaveValue('First unsent edit');
  await expect(second.getByLabel('Name', { exact: true })).toHaveValue('');
  await first.getByRole('button', { name: 'Navigate' }).click();
  await prompt.getByRole('button', { name: 'Leave without saving' }).click();
  await expect(first.getByText('Navigated')).toBeVisible();
});
