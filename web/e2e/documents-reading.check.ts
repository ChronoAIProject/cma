import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const examples = [
  { kind: 'paragraph', markdown: 'A saved paragraph.', text: 'A saved paragraph.' },
  { kind: 'table', markdown: '| Item | Count |\n| --- | --- |\n| Example | 1 |', text: 'Example' },
] as const;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const example of examples) {
      test(`LOCAL ${example.kind} exposes read-only semantics in Preview at ${width}px ${theme}`, async ({
        page,
        baseURL,
      }) => {
        await page.setViewportSize({ width, height: 900 });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const fixture = new LocalDocuments();
        fixture.markdown = example.markdown;
        await fixture.route(page, baseURL!);
        await page.goto(`/artifacts/${documentId}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        const preview = page.getByRole('button', { name: 'Preview', exact: true });
        const edit = page.getByRole('button', { name: 'Edit', exact: true });
        await expect(content).toBeEditable();
        const original = await content.elementHandle();
        await preview.press('Enter');
        await expect(preview).toBeFocused();
        await expect(content).toHaveAttribute('contenteditable', 'false');
        await expect(content).toHaveAttribute('aria-readonly', 'true');
        await expect(content).not.toBeEditable();
        await expect(content).toContainText(example.text);
        if (example.kind === 'table') await expect(content.getByRole('table')).toBeVisible();
        await edit.press('Enter');
        await expect(edit).toBeFocused();
        await expect(content).toBeEditable();
        await expect(content).toHaveAttribute('aria-readonly', 'false');
        expect(await content.evaluate((node, initial) => node === initial, original)).toBe(true);
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      });
    }
  }
}
