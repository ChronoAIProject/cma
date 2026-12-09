import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

const image = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';
const code = ['Heading', String.fromCharCode(96).repeat(3), 'sample'].join('\n');

async function paste(content: Locator, type: 'text/html' | 'text/plain', source: string) {
  await content.focus();
  await content.evaluate(
    (node, { type, source }) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData(type, source);
      node.dispatchEvent(
        new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }),
      );
    },
    { type, source },
  );
}

async function saveAndReopen(page: Page, content: Locator, fixture: LocalDocuments) {
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeEnabled();
  await expect(content).toBeFocused();
  let finish!: () => void;
  fixture.saveGate = new Promise<void>((resolve) => {
    finish = resolve;
  });
  try {
    await page.keyboard.press('ControlOrMeta+s');
    await expect(content).toHaveAttribute('contenteditable', 'false');
    await expect(content).toBeFocused();
  } finally {
    finish();
  }
  await expect(page.locator('.document-workspace__save-status')).toHaveText('Saved');
  await expect(content).toBeFocused();
  expect(fixture.writes).toHaveLength(1);
  await page.reload();
}

test('LOCAL pasted column widths, cell headings and quoted link titles survive saving', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.markdown = '';
  await fixture.route(page, baseURL!);
  await page.goto('/artifacts/' + documentId);
  const content = page.getByRole('textbox', { name: 'Document content', exact: true });
  const href = 'https://example.test/release';
  const title = 'Release "May" notes';
  await paste(
    content,
    'text/html',
    '<table><colgroup><col width="520"><col width="180"></colgroup>' +
      '<tr><th>Left</th><th>Right</th></tr>' +
      '<tr><td><p>Body</p><h2>Section</h2></td><td><h3>Subsection</h3></td></tr></table>' +
      '<p><a href="' +
      href +
      '" title="Release &quot;May&quot; notes"><strong>Read the release notes</strong></a></p>',
  );

  const expectContents = async () => {
    const columns = content.locator('col');
    await expect(columns).toHaveCount(2);
    await expect(columns.nth(0)).toHaveCSS('width', '520px');
    await expect(columns.nth(1)).toHaveCSS('width', '180px');
    await expect(content.locator('td p + h2')).toHaveText('Section');
    await expect(content.locator('td h3:only-child')).toHaveText('Subsection');
    const link = content.getByRole('link', { name: 'Read the release notes', exact: true });
    await expect(link).toHaveAttribute('href', href);
    await expect(link).toHaveAttribute('title', title);
    await expect(link.locator('strong')).toHaveText('Read the release notes');
  };
  await expectContents();
  await saveAndReopen(page, content, fixture);
  await expectContents();
  await page.getByRole('button', { name: 'Preview', exact: true }).click();
  await expect(content).toHaveAttribute('contenteditable', 'false');
  await expectContents();
  expect(fixture.boundary.errors).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(width + 'px ' + theme, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test.beforeEach(async ({ page }) => {
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('LOCAL pasted image descriptions and literal code fences survive save and reload', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '';
        await fixture.route(page, baseURL!);
        await page.goto('/artifacts/' + documentId);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        const picture = content.getByRole('img', { name: '结果 ] 说明', exact: true });
        const blocks = content.locator('pre code');
        const paragraphs = content.locator(':scope > p');
        const assertContent = async () => {
          await expect(picture).toBeVisible();
          await expect(picture).toHaveAttribute('src', image);
          await expect
            .poll(() => picture.evaluate((element: HTMLImageElement) => element.naturalWidth))
            .toBe(1);
          await expect(blocks).toHaveCount(1);
          expect(await blocks.textContent()).toBe(code);
          await expect(paragraphs).toHaveText(['Before image', 'Second control paragraph']);
        };
        await paste(
          content,
          'text/html',
          '<p>Before image</p><img src="' +
            image +
            '" alt="结果 ] 说明">' +
            '<pre><code>' +
            code +
            '</code></pre><p>Second control paragraph</p>',
        );
        await assertContent();
        await saveAndReopen(page, content, fixture);
        await assertContent();
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      });

      test('LOCAL pasted plain text survives save and reload as paragraphs', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '';
        await fixture.route(page, baseURL!);
        await page.goto('/artifacts/' + documentId);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        const lines = [
          'QA start',
          '# plain label',
          '---',
          '## another label',
          '> literal quote',
          'Final text',
        ];
        const paragraphs = content.locator(':scope > p');
        await paste(content, 'text/plain', lines.join('\n'));
        await expect(paragraphs).toHaveText(lines);
        await saveAndReopen(page, content, fixture);
        await expect(paragraphs).toHaveText(lines);
        await expect(content.locator('h1, h2, hr, blockquote')).toHaveCount(0);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      });
    });
  }
}
