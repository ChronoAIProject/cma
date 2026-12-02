import { expect, test } from '@playwright/test';

for (const shape of [
  { label: 'Trigger', nested: 'presentation.title' },
  { label: 'Channel', nested: 'profile.model.model' },
]) {
  test(`${shape.label} resolver identifies objects but loses array indices`, async ({ page }) => {
    await page.goto('/e2e/schema-resolver.fixture.html');
    const form = page.getByRole('form', { name: shape.label });
    const submit = form.getByRole('button', { name: 'Validate', exact: true });
    const nested = form.getByRole('textbox', { name: shape.nested, exact: true });
    const result = form.getByLabel('Result');
    await submit.click();
    await expect(result).toHaveText('Valid');
    await form.getByRole('button', { name: 'Invalidate nested field' }).click();
    await submit.click();
    await expect(result).toHaveText('Invalid');
    await expect(form.getByLabel('Nested error')).toHaveText('Check this value.');
    await expect(nested).toBeFocused();
    await nested.fill('Valid text');
    await form.getByRole('button', { name: 'Invalidate second row' }).click();
    await submit.click();
    await expect(form.getByLabel('Array error')).toHaveText('Check this value.');
    await expect(form.getByLabel('Second row error')).toBeEmpty();
  });
}

test('Trigger scoped validation misses a later failure when an earlier field is invalid', async ({
  page,
}) => {
  await page.goto('/e2e/schema-resolver.fixture.html');
  const form = page.getByRole('form', { name: 'Trigger' });
  await form.getByRole('button', { name: 'Invalidate nested field' }).click();
  await form.getByRole('button', { name: 'Invalidate later field' }).click();
  await form.getByRole('button', { name: 'Validate later field', exact: true }).click();
  await expect(form.getByLabel('Result')).toHaveText('true');
});
