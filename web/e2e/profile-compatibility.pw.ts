import { test, expect } from './harness';

test('COMPAT-TC025 historical Marketplace profile remains read-only', async ({ harness: h }) => {
  const page = await h.open('owner');
  const profile = h.fixture.profiles.sandbox;
  const before = h.commands.length;
  await page.goto(`${h.config.baseURL}/marketplace/sandbox/${profile.id}`);
  await expect(page.getByRole('heading', { name: 'Configure Agents directly' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Use', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Create sandbox', exact: true })).toHaveCount(0);
  await h.flush();
  expect(h.commands.slice(before)).toEqual([]);
  expect(h.journal.resources).toEqual([]);
});
