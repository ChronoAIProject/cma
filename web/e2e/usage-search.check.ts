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
  { label: 'clear and apply', query: '', rows: [target, other] },
] as const;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL empty Sandbox choices stay open and editable at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      metrics.presentationRows = [target];
      metrics.filterPresentationRows = (search) => (search === 'Missing sandbox' ? [] : [target]);
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      await page.goto('/usage');
      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const filter = usage.getByRole('button', { name: 'Sandbox: All my Sandboxes' });
      await filter.press('Enter');
      const search = usage.getByRole('textbox', { name: 'Search sandbox choices' });
      const apply = usage.getByRole('button', { name: 'Search sandbox choices' });
      const choices = usage.getByRole('button', { name: 'Choose sandbox' });
      await expect(choices).toBeVisible();
      await search.fill('Missing sandbox');
      await apply.press('Enter');
      await expect(
        usage.getByRole('status').filter({ hasText: 'No matching sandbox choices.' }),
      ).toBeVisible();
      await expect(choices).toHaveCount(0);
      await expect(filter).toHaveAttribute('aria-expanded', 'true');
      await expect(apply).toBeFocused();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.screenshot({ path: info.outputPath('empty-sandbox-choices.png') });
      await search.fill('New task');
      await apply.press('Enter');
      await choices.press('Enter');
      const result = page.getByRole('menu', { name: 'Choose sandbox' }).getByRole('menuitemradio');
      await expect(result).toHaveCount(1);
      await expect(result).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(usage.getByRole('button', { name: `Sandbox: ${sandboxName}` })).toBeFocused();
    });
  }
}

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
      await metrics.route(page);
      await metrics.session(page);
      await page.goto('/usage');

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const resources = usage.getByRole('region', { name: 'Your usage resources' });
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      const search = usage.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
      const hint = 'Copy the ID below the Sandbox name.';
      await expect(search).toHaveAccessibleDescription(hint);
      await expect(usage.getByText(hint)).toBeVisible();
      await search.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('search-hint.png') });
      const row = resources.getByRole('row').filter({ hasText: sandboxName });
      await expect(row.getByText('Sandbox ID', { exact: true })).toBeVisible();
      const id = row.getByRole('group', { name: `Sandbox ID: ${sandboxId}`, exact: true });
      await expect(id).toBeVisible();
      await expect(id).toHaveText(displayId);
      expect(await renderedTextLines(id.locator('code'))).toBe(1);
      expect(await id.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(
        true,
      );
      await row.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('sandbox-id.png') });
      await id.focus();
      await page.keyboard.press('Tab');
      const copy = row.getByRole('button', {
        name: `Copy Sandbox ID for ${sandboxName}`,
        exact: true,
      });
      await expect(copy).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(row.getByRole('status')).toHaveText('Sandbox ID copied');
      const copied = await page.evaluate(() => sessionStorage.getItem('copied-sandbox-id'));
      expect(copied).toBe(sandboxId);
      await page.evaluate(() => {
        navigator.clipboard.writeText = async () => {
          throw new Error('Clipboard denied');
        };
      });
      await page.keyboard.press('Enter');
      await expect(row.getByRole('status')).toContainText('Copy unavailable');
      const fullValue = row.getByText(sandboxId, { exact: true });
      await expect(fullValue).toBeVisible();
      await expect(fullValue).toHaveCSS('white-space', 'normal');
      await expect(fullValue).toHaveCSS('overflow-wrap', 'anywhere');
      await expect(copy).toBeFocused();

      for (const { label, query, rows } of cases) {
        await test.step(label, async () => {
          const value = label === 'copied full ID' ? copied! : query;
          await search.fill(value);
          await usage.getByRole('button', { name: 'Apply usage filters' }).click();
          await expect.poll(() => new URL(page.url()).searchParams.get('search') ?? '').toBe(value);
          if (value) {
            await expect.poll(() => metrics.creates.at(-1)?.input.filters?.search).toBe(value);
          }
          const plural = rows.length === 1 ? 'Sandbox' : 'Sandboxes';
          await expect(
            usage.getByText(`${rows.length} ${plural} · 0 running`, { exact: true }),
          ).toBeVisible();
          for (const sandbox of [target, other]) {
            const match = usage.getByRole('row').filter({ hasText: sandbox.name });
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
