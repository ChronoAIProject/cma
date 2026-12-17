import { expect, test, type Page } from '@playwright/test';
import type { Editor } from '@tiptap/core';
import { documentCapacityAppearance } from './documents-capacity.fixture';
import { LocalDocuments, documentId } from './documents.fixture';

async function openDocument(page: Page, baseURL: string, width: number, theme: 'light' | 'dark') {
  await documentCapacityAppearance(page, width, theme);
  const fixture = new LocalDocuments();
  fixture.markdown = '# Saved body';
  await fixture.route(page, baseURL);
  await page.goto(`/artifacts/${documentId}`);
  await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
  await expect(page.getByRole('textbox', { name: 'Document content' })).toHaveText('Saved body');
  return fixture;
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    const variant = `${width}px ${theme}`;

    test(`LOCAL title validation and document Save shortcut at ${variant}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = await openDocument(page, baseURL!, width, theme);
      const title = page.getByRole('textbox', { name: 'Document title' });
      const content = page.getByRole('textbox', { name: 'Document content' });
      const save = page.getByRole('button', { name: 'Save', exact: true });
      const alerts = page.getByRole('region', { name: 'Document', exact: true }).getByRole('alert');
      for (const spaces of ['   ', ' ']) {
        await title.fill(spaces);
        await title.press('Tab');
        await expect(title).toHaveAttribute('aria-invalid', 'true');
        await expect(title).toHaveAccessibleDescription('Enter a document title.');
        await expect(alerts).toHaveText('Enter a document title.');
        await expect(save).toBeDisabled();
        await expect(content).toHaveText('Saved body');
        expect(fixture.writes).toEqual([]);
        await title.fill('Product brief');
        await expect(title).not.toHaveAttribute('aria-invalid');
        await expect(alerts).toHaveCount(0);
      }

      for (const [chord, label] of [
        ['Meta+s', 'Updated with Command'],
        ['Control+s', 'Updated with Control'],
      ]) {
        let release!: () => void;
        fixture.saveGate = new Promise<void>((resolve) => {
          release = resolve;
        });
        const saved = fixture.writes.length;
        try {
          await title.fill(label!);
          await title.press(chord!);
          await expect.poll(() => fixture.writes.length).toBe(saved + 1);
          await expect(title).toHaveAttribute('readonly', '');
          await expect(title).toBeFocused();
          await title.press(chord!);
          expect(fixture.writes).toHaveLength(saved + 1);
        } finally {
          release();
        }
        await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
        await expect(title).toBeFocused();
        expect(fixture.writes.at(-1)?.body).toMatchObject({
          title: label,
          markdown: '# Saved body',
        });
      }
      expect(fixture.boundary.unexpected).toEqual([]);
    });

    test(`LOCAL Undo and Redo follow history without dropping focus at ${variant}`, async ({
      page,
      baseURL,
    }) => {
      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
      const fixture = await openDocument(page, baseURL!, width, theme);
      const content = page.getByRole('textbox', { name: 'Document content' });
      const undo = page.getByRole('button', { name: 'Undo', exact: true });
      const redo = page.getByRole('button', { name: 'Redo', exact: true });
      await expect(undo).toBeDisabled();
      await expect(redo).toBeDisabled();
      await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
      await expect(content).toBeEditable();
      await content.focus();
      await expect(content).toBeFocused();
      await page.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowRight' : 'End');
      // Wait for ProseMirror to adopt the keyboard selection before typing.
      await expect
        .poll(() =>
          content.evaluate((node) => {
            const { empty, $head } = (node as HTMLElement & { editor: Editor }).editor.state
              .selection;
            return (
              empty &&
              $head.parent.type.name === 'heading' &&
              $head.parentOffset === $head.parent.content.size
            );
          }),
        )
        .toBe(true);
      await page.keyboard.insertText(' revised');
      await expect(content).toHaveText('Saved body revised');
      await expect(undo).toBeEnabled();
      await expect(redo).toBeDisabled();

      await undo.focus();
      await page.keyboard.press('Enter');
      await expect(content).toHaveText('Saved body');
      await expect(undo).toBeDisabled();
      await expect(undo).toBeFocused();
      await expect(redo).toBeEnabled();
      await redo.click();
      await expect(content).toHaveText('Saved body revised');
      await expect(redo).toBeDisabled();
      await expect(redo).toBeFocused();
      await expect(undo).toBeEnabled();
      expect(fixture.writes).toEqual([]);
    });

    test(`LOCAL comment paste preserves its ending and enforces UTF-8 bytes at ${variant}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = await openDocument(page, baseURL!, width, theme);
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
      await page.getByRole('button', { name: 'Comments', exact: true }).click();
      const panel = page.getByRole('region', { name: 'Document comments' });
      const composer = panel.getByRole('textbox', { name: 'Add a comment' });
      const submit = panel.getByRole('button', { name: 'Comment', exact: true });
      const paste = async (text: string) => {
        await page.evaluate((value) => navigator.clipboard.writeText(value), text);
        await composer.focus();
        await composer.press('ControlOrMeta+A');
        await composer.press('ControlOrMeta+V');
        await expect(composer).toHaveValue(text);
        await expect(composer).toBeFocused();
      };

      await paste('a'.repeat(4000) + 'END');
      await expect(submit).toBeEnabled();
      await paste('b'.repeat(4000) + 'TAIL');
      await expect(submit).toBeEnabled();
      const byteLimit = 'é'.repeat(4096);
      await paste(byteLimit + 'TAIL');
      await expect(submit).toBeDisabled();
      await expect(composer).toHaveAccessibleDescription('Shorten your comment to 8 KiB or less.');
      await expect(panel.getByRole('alert')).toBeVisible();
      expect(fixture.writes).toEqual([]);

      await paste(byteLimit);
      await expect(composer).not.toHaveAttribute('aria-invalid');
      await expect(panel.getByRole('alert')).toHaveCount(0);
      await submit.click();
      await expect.poll(() => fixture.comments.map(({ body }) => body)).toEqual([byteLimit]);
    });
  }
}
