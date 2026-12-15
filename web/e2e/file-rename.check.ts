import { createHash } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

for (const width of [390, 1600]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test(`LOCAL renames a file with the keyboard in ${colorScheme} at ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      fixture.boundary.fileRename = true;
      let name = 'notes.txt';
      const content = 'Keep these notes';
      const bytes = Buffer.from(content);
      const sha256 = createHash('sha256').update(bytes).digest('hex');
      const pathFor = (directory: string, file: string) =>
        directory ? `${directory}/${file}` : file;
      let directory = '';
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme });
        await fixture.route(page, baseURL!);
        await page.route('**/api/v1/agents/agt_contract/files/tree?*', (route) => {
          directory = new URL(route.request().url()).searchParams.get('path') ?? '';
          return route.fulfill({
            json: {
              path: directory,
              entries: [
                {
                  path: pathFor(directory, name),
                  name,
                  kind: 'file',
                  hidden: false,
                  size_bytes: bytes.length,
                },
              ],
            },
          });
        });
        await page.route('**/api/v1/agents/agt_contract/files/content?*', (route) => {
          const path = new URL(route.request().url()).searchParams.get('path');
          expect(path).toBe(pathFor(directory, name));
          return route.fulfill({
            json: {
              path,
              size_bytes: bytes.length,
              sha256,
              content_base64: bytes.toString('base64'),
            },
          });
        });
        await page.route('**/api/v1/agents/agt_contract/files/rename', (route) => {
          expect(route.request().method()).toBe('POST');
          const expected = {
            path: pathFor(directory, name),
            new_path: pathFor(directory, 'notes-old.txt'),
          };
          expect(route.request().postDataJSON()).toEqual(expected);
          name = 'notes-old.txt';
          return route.fulfill({ json: expected });
        });

        await page.goto('/agents/agt_contract');
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          colorScheme === 'dark',
        );
        await page.getByRole('button', { name: 'Show Agent files', exact: true }).click();
        const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
        await expect(computer.getByRole('tab', { name: 'Files', exact: true })).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await computer.getByRole('button', { name: 'notes.txt', exact: true }).click();
        const preview = computer.getByRole('region', { name: 'File preview' });
        await expect(preview.getByRole('textbox', { name: 'Contents of notes.txt' })).toHaveValue(
          content,
        );
        const renameButton = preview.getByRole('button', { name: 'Rename file' });
        const nameInput = preview.getByRole('textbox', { name: 'New file name' });
        const renamedFile = computer.getByRole('button', { name: 'notes-old.txt', exact: true });
        await renameButton.focus();
        await page.keyboard.press('Enter');
        await expect(nameInput).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(preview.getByRole('button', { name: 'Cancel', exact: true })).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(nameInput).toHaveCount(0);
        await expect(renameButton).toBeFocused();

        await page.keyboard.press('Enter');
        await expect(nameInput).toBeFocused();
        await nameInput.fill('notes-old.txt');
        await page.keyboard.press('Enter');
        await expect(renamedFile).toBeFocused();
        await expect(renamedFile).toHaveAttribute('aria-current', 'true');
        await expect(
          preview.getByRole('textbox', { name: 'Contents of notes-old.txt' }),
        ).toHaveValue(content);
        await computer.getByRole('button', { name: 'Refresh files' }).click();
        await expect(renamedFile).toBeVisible();
        await expect(computer.getByRole('button', { name: 'notes.txt', exact: true })).toHaveCount(
          0,
        );
      } finally {
        await fixture.close(page);
      }
    });
  }
}
