import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(
      'LOCAL file delete confirmation keeps keyboard order at ' + width + 'px in ' + theme,
      async ({ page, baseURL }, info) => {
        await page.setViewportSize({ width, height: 900 });
        await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
        const fixture = new LocalAgentV2();
        const names = ['report.docx', 'table.xlsx'];
        try {
          await fixture.route(page, baseURL!);
          await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) => {
            const path = new URL(route.request().url()).searchParams.get('path') ?? '';
            return route.fulfill({
              json: {
                path,
                entries: names.map((name) => ({
                  path: [path, name].filter(Boolean).join('/'),
                  name,
                  kind: 'file',
                  size_bytes: 2 * 1024 * 1024,
                  hidden: false,
                })),
              },
            });
          });
          const deletions: string[] = [];
          page.on('request', (request) => {
            if (request.method() === 'DELETE') deletions.push(new URL(request.url()).pathname);
          });
          await page.goto('/agents/agt_contract');
          await page.getByRole('button', { name: 'Show Agent details', exact: true }).click();
          await page.getByRole('button', { name: 'Browse files', exact: true }).click();
          const dialog = page.getByRole('dialog', { name: 'Files', exact: true });
          const remove = dialog.getByRole('button', { name: 'Delete file' });
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          for (const name of names) {
            await dialog.getByRole('button', { name, exact: true }).press('Enter');
            await remove.press('Enter');
            const prompt = dialog.getByRole('alert').filter({ hasText: name });
            const cancel = prompt.getByRole('button', { name: 'Cancel' });
            await expect(cancel).toBeFocused();
            await page.keyboard.press('Tab');
            await expect(prompt.getByRole('button', { name: 'Confirm' })).toBeFocused();
            await page.keyboard.press('Shift+Tab');
            await expect(cancel).toBeFocused();
            if (name === names[0])
              await prompt.screenshot({ path: info.outputPath('delete-focus.png') });
            await page.keyboard.press('Enter');
            await expect(prompt).toHaveCount(0);
            await expect(remove).toBeFocused();
          }
          expect(deletions).toEqual([]);
          expect(fixture.boundary.errors).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      },
    );
  }
}
