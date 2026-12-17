import { createHash } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { previewFileListing, setupHtmlPreview } from './html-preview-fixtures';

const shell = '**/html-preview-renderer.html';
const longName = previewFileListing('', 0)[0]!.name;
const reports = new Map([
  ['clean.html', '<h1>Clean report</h1>'],
  ['empty.html', ' '],
  ['filtered.html', '<script>/* omitted */</script>'],
  [longName, '<h1>Recovered report</h1><a href="https://example.test">Read more</a>'],
]);

for (const colorScheme of ['light', 'dark'] as const) {
  test.describe(colorScheme, () => {
    test.use({ colorScheme, viewport: { width: 390, height: 844 } });

    test('replaces the selected path and keeps Retry clickable after switching views', async ({
      page,
      baseURL,
    }) => {
      await setupHtmlPreview(page, baseURL!);
      await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) => {
        const path = new URL(route.request().url()).searchParams.get('path') ?? '';
        return route.fulfill({
          json: {
            path,
            entries: [...reports].map(([name, source]) => ({
              name,
              path: path ? `${path}/${name}` : name,
              size_bytes: Buffer.byteLength(source),
              hidden: false,
              kind: 'file',
            })),
          },
        });
      });
      await page.route('**/api/v1/agents/agt_contract/files/content**', (route) => {
        const path = new URL(route.request().url()).searchParams.get('path')!;
        const bytes = Buffer.from(reports.get(path.split('/').at(-1)!)!);
        return route.fulfill({
          json: {
            path,
            size_bytes: bytes.length,
            content_base64: bytes.toString('base64'),
            sha256: createHash('sha256').update(bytes).digest('hex'),
          },
        });
      });
      await page.goto('/agents/agt_contract');
      await page.getByRole('button', { name: 'Show Agent files' }).click();
      const computer = page.getByRole('complementary', { name: 'Agent computer' });
      await expect(computer.getByRole('tab', { name: 'Files', exact: true })).toHaveAttribute(
        'aria-selected',
        'true',
      );
      const preview = computer.getByRole('region', { name: 'File preview' });
      const selectedPath = preview.getByLabel('Selected file');
      const select = (name: string) => computer.getByRole('button', { name, exact: true }).click();
      await select('clean.html');
      await expect(page.frameLocator('iframe').getByText('Clean report')).toBeVisible();
      for (const name of ['empty.html', 'filtered.html']) {
        await select(name);
        await expect(preview.getByText('No content remains to preview.')).toBeVisible();
        await expect.soft(selectedPath).toHaveText([new RegExp(`${name}$`)]);
      }

      await page.route(shell, (route) => route.abort());
      await select(longName);
      const retry = preview.getByRole('button', { name: 'Retry preview' });
      await expect(retry).toBeVisible({ timeout: 8000 });
      await expect.soft(selectedPath).toHaveText([new RegExp(`${longName}$`)]);
      await preview.getByRole('tab', { name: 'Code' }).click();
      await expect(preview.getByRole('textbox')).toHaveValue(reports.get(longName)!);
      await preview.getByRole('tab', { name: 'Preview' }).click();
      await expect(retry).toBeVisible({ timeout: 8000 });
      await page.unroute(shell);
      await retry.click({ timeout: 4000 });
      await expect(page.frameLocator('iframe').getByText('Recovered report')).toBeVisible();
      await expect(preview.getByRole('button', { name: 'Copy path' })).toHaveCount(1);
    });
  });
}
