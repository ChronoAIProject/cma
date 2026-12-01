import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const forms = [
  { trigger: 'New file', label: 'File name', draft: 'draft.txt', next: 'New folder' },
  { trigger: 'New folder', label: 'Folder name', draft: 'draft-folder', next: 'Upload' },
] as const;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL active file and folder creation keep draft and focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.route('**/api/v1/agents/*/files/tree?*', (route) =>
        route.fulfill({
          json: {
            path: new URL(route.request().url()).searchParams.get('path') ?? '',
            entries: [],
          },
        }),
      );
      const writes: string[] = [];
      page.on('request', (request) => {
        if (
          request.method() !== 'GET' &&
          /\/agents\/[^/]+\/files(?:\/|$)/.test(new URL(request.url()).pathname)
        )
          writes.push(request.method());
      });
      try {
        await page.goto(`/agents/${fixture.boundary.agent.id}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await page.getByRole('button', { name: 'Show Agent details', exact: true }).press('Enter');
        await page.getByRole('button', { name: 'Browse files' }).press('Enter');
        const files = page.getByRole('dialog', { name: 'Files', exact: true });
        await expect(files).toBeVisible();
        for (const { trigger, label, draft, next } of forms) {
          const opener = files.getByRole('button', { name: trigger, exact: true });
          const field = files.getByRole('textbox', { name: label, exact: true });
          const create = files.getByRole('button', { name: 'Create', exact: true });
          const cancel = files.getByRole('button', { name: 'Cancel', exact: true });
          const cancelAndResume = async () => {
            await expect(field).toBeFocused();
            await page.keyboard.press('Tab');
            await expect(cancel).toBeFocused();
            await page.keyboard.press('Enter');
            await expect(field).toHaveCount(0);
            await expect(files).toBeVisible();
            await expect(opener).toBeFocused();
            await expect(opener).not.toHaveCSS('box-shadow', 'none');
            await page.keyboard.press('Tab');
            await expect(files.getByRole('button', { name: next, exact: true })).toBeFocused();
          };
          await opener.press('Enter');
          await expect(field).toHaveValue('');
          await cancelAndResume();
          await opener.press('Enter');
          await field.fill(draft);
          await opener.click();
          await expect(field).toBeFocused();
          await expect(field).toHaveValue(draft);
          await expect(create).toBeEnabled();
          await opener.press('Enter');
          await expect(field).toBeFocused();
          await expect(field).toHaveValue(draft);
          await expect(create).toBeEnabled();
          await page.screenshot({ path: info.outputPath(`${label}-reopened.png`) });
          await cancelAndResume();
          await opener.press('Enter');
          await expect(field).toHaveValue('');
          const invalid = '名'.repeat(86);
          await field.fill(invalid);
          await expect(field).toHaveAccessibleDescription(/at most 255 UTF-8 bytes/);
          await opener.press('Enter');
          await expect(field).toHaveValue(invalid);
          await expect(field).toHaveAccessibleDescription(/at most 255 UTF-8 bytes/);
          await expect(create).toBeDisabled();
          await cancelAndResume();
        }
        expect(writes).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
