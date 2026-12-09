import { expect, test, type Locator } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const snippet = 'const value = `delta`';
const escapedSnippet = 'quote `one` and \\`two\\`';
const richClipboard =
  '<p>Second <code>' +
  snippet +
  '</code> and <code>' +
  escapedSnippet +
  '</code> end.</p>' +
  '<table><tr><th colspan="2">Group</th></tr><tr><th>A</th><th>B</th></tr>' +
  '<tr><td rowspan="2">Region</td><td>one</td></tr><tr><td>two</td></tr></table>' +
  '<ol start="0"><li>First position</li><li>Next position</li></ol>' +
  '<p>After the table.</p>';

async function paste(editor: Locator, format: 'text/html' | 'text/plain', value: string) {
  await editor.evaluate(
    (element, { format, value }) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData(format, value);
      element.dispatchEvent(
        new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }),
      );
    },
    { format, value },
  );
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test('LOCAL rich and plain clipboard content survives saving an Artifact', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = 'Replace this text.\n';
        await fixture.route(page, baseURL!);
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await page.goto('/artifacts/' + documentId);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);

        const editor = page.getByRole('textbox', { name: 'Document content' });
        await expect(editor).toBeEditable();
        await editor.press('ControlOrMeta+a');
        await paste(editor, 'text/plain', 'first\n\n\nlast');
        await expect(editor).toBeFocused();
        await expect(editor.locator(':scope > p')).toHaveText(['first', '', '', 'last']);
        await editor.press('End');
        await editor.press('Enter');
        await paste(editor, 'text/html', richClipboard);
        await expect(editor).toBeFocused();

        const expectContents = async () => {
          await expect(editor.locator(':scope > p')).toHaveText([
            'first',
            '',
            '',
            'last',
            'Second ' + snippet + ' and ' + escapedSnippet + ' end.',
            'After the table.',
          ]);
          await expect(editor.locator('p > code')).toHaveText([snippet, escapedSnippet]);
          const rows = editor.getByRole('table').getByRole('row');
          await expect(rows).toHaveCount(4);
          await expect(rows.nth(0).getByRole('columnheader')).toHaveAttribute('colspan', '2');
          await expect(rows.nth(1).getByRole('columnheader')).toHaveText(['A', 'B']);
          await expect(rows.nth(2).getByRole('cell')).toHaveText(['Region', 'one']);
          await expect(rows.nth(2).getByRole('cell').first()).toHaveAttribute('rowspan', '2');
          await expect(rows.nth(3).getByRole('cell')).toHaveText(['two']);
          const list = editor.locator('ol');
          await expect(list).toHaveAttribute('start', '0');
          await expect(list.getByRole('listitem')).toHaveText(['First position', 'Next position']);
        };
        await expectContents();
        await editor.press('ControlOrMeta+s');
        await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
        expect(fixture.writes.map((write) => write.method)).toEqual(['PATCH']);
        await page.reload();
        await expectContents();
      });
    });
  }
}
