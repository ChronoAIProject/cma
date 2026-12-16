import { expect, test } from '@playwright/test';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics, renderedTextLines } from './usage-metrics.fixture';

const sandboxId = 'sbx_0123456789abcdef0123456789abcdef';
const sandboxName = 'New task sandbox fedcba9876543210fedcba9876543210';
const displayId = 'sbx_0123456789…89abcdef';
const target = {
  ...metricRow,
  sandbox_id: sandboxId,
  name: sandboxName,
  status: 'paused' as const,
};
const other = {
  ...metricRow,
  sandbox_id: 'sbx_11111111111111111111111111111111',
  name: 'Build Sandbox',
  status: 'paused' as const,
};
const cases = [
  { label: 'full name', query: sandboxName, rows: [target] },
  { label: 'name prefix', query: 'New task sandbox fedc', rows: [target] },
  { label: 'copied full ID', query: sandboxId, rows: [target] },
  { label: 'visible ID prefix', query: 'sbx_01234567', rows: [target] },
  { label: 'ID prefix without sbx_', query: '01234567', rows: [target] },
  { label: 'shortened ID as displayed', query: displayId, rows: [target] },
  { label: 'misleading suffix in the name', query: 'fedcba9876543210', rows: [] },
  { label: 'clear search', query: '', rows: [target, other] },
] as const;

test('LOCAL empty personal Sandbox search keeps the query available for keyboard recovery', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page);
  await page.goto('/usage');

  const usage = page.getByRole('dialog', { name: 'Your usage' });
  const discovery = usage.getByRole('button', { name: 'Sandbox: All my Sandboxes' });
  await discovery.press('Enter');
  const search = usage.getByRole('textbox', { name: 'Search sandbox choices', exact: true });
  const submitSearch = usage.getByRole('button', { name: 'Search sandbox choices', exact: true });
  await search.fill('empty');
  await page.keyboard.press('Tab');
  await expect(submitSearch).toBeFocused();
  await page.keyboard.press('Enter');

  await expect(usage.getByText('No matching sandbox choices.', { exact: true })).toBeVisible();
  const picker = usage.getByRole('button', { name: 'Choose sandbox', exact: true });
  await expect(picker).toBeDisabled();
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await expect(picker).not.toBeFocused();
  await expect(page.getByRole('listbox', { name: 'Choose sandbox' })).toHaveCount(0);
  await expect(discovery).toHaveAttribute('aria-expanded', 'true');
  await expect(search).toHaveValue('empty');

  await search.clear();
  await submitSearch.press('Enter');
  await expect(picker).toBeEnabled();
  await picker.press('Enter');
  const list = page.getByRole('listbox', { name: 'Choose sandbox', exact: true });
  const option = list.getByRole('option', { name: /^Research Sandbox \(/ });
  await expect(option).toBeVisible();
  await expect(list.getByRole('option', { name: 'Select a choice' })).toHaveCount(0);
  await option.press('Enter');
  await expect(usage.getByRole('button', { name: 'Sandbox: Research Sandbox' })).toBeVisible();
  expect(boundary.writes).toEqual([]);
});

test('LOCAL Sandbox choice search preserves the applied report range', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page);
  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await usage.getByRole('button', { name: 'Usage time range' }).click();
  await page.getByRole('option', { name: 'Last hour', exact: true }).click();
  await expect(page).toHaveURL(/\?range=1h$/);
  const originalUrl = page.url();
  await expect(usage.getByRole('button', { name: 'Apply usage filters' })).toHaveCount(0);
  await usage.getByRole('button', { name: 'Sandbox: All my Sandboxes' }).click();
  const search = usage.getByRole('textbox', { name: 'Search sandbox choices', exact: true });
  await search.fill('empty');
  await search.press('Enter');
  await expect(page).toHaveURL(originalUrl);
  await expect(usage.getByText('No matching sandbox choices.')).toBeVisible();

  await search.clear();
  await usage.getByRole('button', { name: 'Search sandbox choices', exact: true }).click();
  await expect(usage.getByRole('button', { name: 'Choose sandbox', exact: true })).toBeEnabled();
  await expect(page).toHaveURL(originalUrl);
  await expect(usage.getByRole('button', { name: 'Usage time range' })).toHaveText('Last hour');
});

test('LOCAL an empty report search retains the chosen Sandbox name', async ({ page, baseURL }) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  metrics.presentationRows = [target];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page);
  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  const selected = usage.getByRole('button', { name: `Sandbox: ${sandboxName}`, exact: true });
  const search = usage.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
  const row = usage.getByRole('row').filter({ hasText: sandboxName });
  await usage.getByRole('button', { name: 'Sandbox: All my Sandboxes' }).click();
  await usage.getByRole('button', { name: 'Choose sandbox', exact: true }).click();
  await page.getByRole('option', { name: `${sandboxName} (${sandboxId})`, exact: true }).click();
  await expect.poll(() => new URL(page.url()).searchParams.get('sandbox')).toBe(sandboxId);
  await expect(row).toBeVisible();
  await expect(selected).toBeVisible();
  await search.fill('empty');
  await expect(usage.getByText('No Sandboxes match this selection.')).toBeVisible();
  await expect(row).toHaveCount(0);
  await expect(selected).toBeVisible();

  await page.reload();
  await expect(usage.getByText('No Sandboxes match this selection.')).toBeVisible();
  await expect(
    usage.getByRole('button', { name: `Sandbox: ${sandboxId}`, exact: true }),
  ).toBeVisible();
  await search.clear();
  await expect.poll(() => new URL(page.url()).searchParams.get('search')).toBeNull();
  await expect(row).toBeVisible();
  await expect(selected).toBeVisible();
});

for (const theme of ['light', 'dark'] as const) {
  for (const [width, height] of [
    [375, 812],
    [390, 844],
    [1600, 900],
  ] as const) {
    test(`LOCAL matches the Sandbox name and searchable ID at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.presentationRows = [target, other];
      metrics.filterPresentationRows = (search) => {
        const match = cases.find(({ query }) => query === search);
        if (!match) throw new Error('Unexpected Usage search query');
        return [...match.rows];
      };
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => {
        localStorage.setItem('cma:appearance', value);
        Object.defineProperty(navigator, 'clipboard', {
          value: {
            writeText: async (text: string) => sessionStorage.setItem('copied-sandbox-id', text),
          },
        });
      }, theme);
      await boundary.route(page, baseURL!);
      await page.route(new URL('/api/v1/telemetry/browser', baseURL).href, async (route) => {
        expect(route.request().method()).toBe('POST');
        await route.fulfill({ status: 204 });
      });
      await metrics.route(page);
      await metrics.session(page);
      await page.goto('/usage');

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const resources = usage.getByRole('region', { name: 'Your usage resources' });
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      const search = usage.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
      const hint = 'Open Sandbox details to copy the ID.';
      await expect(search).toHaveAccessibleDescription(hint);
      await expect(usage.getByText(hint)).toBeVisible();
      await search.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('search-hint.png') });
      const table = resources.getByRole('table', { name: 'Sandbox inventory' });
      const row = table.getByRole('row').filter({ hasText: sandboxName });
      await row.getByRole('button', { name: `Details for ${sandboxName}`, exact: true }).click();
      const details = page.getByRole('dialog', {
        name: `Sandbox details for ${sandboxName}`,
        exact: true,
      });
      await expect(details.getByText('Sandbox ID', { exact: true })).toBeVisible();
      const id = details.getByRole('group', { name: `Sandbox ID: ${sandboxId}`, exact: true });
      await expect(id).toBeVisible();
      await expect(id).toHaveText(displayId);
      expect(await renderedTextLines(id.locator('code'))).toBe(1);
      expect(await id.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(
        true,
      );
      await id.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('sandbox-id.png') });
      await id.focus();
      await page.keyboard.press('Tab');
      const copy = details.getByRole('button', {
        name: `Copy Sandbox ID for ${sandboxName}`,
        exact: true,
      });
      await expect(copy).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(details.getByRole('status')).toHaveText('Sandbox ID copied');
      const copied = await page.evaluate(() => sessionStorage.getItem('copied-sandbox-id'));
      expect(copied).toBe(sandboxId);
      await page.evaluate(() => {
        navigator.clipboard.writeText = async () => {
          throw new Error('Clipboard denied');
        };
      });
      await page.keyboard.press('Enter');
      await expect(details.getByRole('status')).toContainText('Copy unavailable');
      const fullValue = details.getByText(sandboxId, { exact: true });
      await expect(fullValue).toBeVisible();
      await expect(fullValue).toHaveCSS('white-space', 'normal');
      await expect(fullValue).toHaveCSS('overflow-wrap', 'anywhere');
      await expect(copy).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(details).toHaveCount(0);

      for (const { label, query, rows } of cases) {
        await test.step(label, async () => {
          const value = label === 'copied full ID' ? copied! : query;
          await search.fill(value);
          await expect.poll(() => new URL(page.url()).searchParams.get('search') ?? '').toBe(value);
          if (value) {
            await expect.poll(() => metrics.creates.at(-1)?.input.filters?.search).toBe(value);
          }
          const plural = rows.length === 1 ? 'Sandbox' : 'Sandboxes';
          await expect(
            resources.getByText(`${rows.length} ${plural} · 50 per page · page 1`, { exact: true }),
          ).toBeVisible();
          for (const sandbox of [target, other]) {
            const match = table.getByRole('row').filter({ hasText: sandbox.name });
            await expect(match).toHaveCount(rows.some((result) => result === sandbox) ? 1 : 0);
          }
          if (rows.length === 0)
            await expect(usage.getByText('No Sandboxes match this selection.')).toBeVisible();
        });
      }
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
