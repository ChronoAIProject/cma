import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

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

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(width + 'px ' + theme, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test.beforeEach(async ({ page }) => {
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('LOCAL pasted rich-text link destinations survive save and reload', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = '';
        await fixture.route(page, baseURL!);
        await page.goto('/artifacts/' + documentId);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        const target = 'https://example.test/manual)v2/page';
        const control = 'https://example.test/manual-v2/page';
        const assertLinks = async () => {
          await expect(content.getByRole('link', { name: 'Manual', exact: true })).toHaveAttribute(
            'href',
            target,
          );
          await expect(content.getByRole('link', { name: 'Control', exact: true })).toHaveAttribute(
            'href',
            control,
          );
          await expect(content).toHaveText('Manual and Control');
        };
        await paste(
          content,
          'text/html',
          `<p><a href="${target}"><strong>Manual</strong></a> and <a href="${control}">Control</a></p>`,
        );
        await assertLinks();
        await saveAndReopen(page, content, fixture);
        await assertLinks();
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      });

      test('LOCAL Preview exposes disabled checklist states and Edit restores keyboard input', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = [
          '[Before](https://example.test/before)',
          '- [ ] Draft\n- [x] Published',
          '[After](https://example.test/after)',
        ].join('\n\n');
        await fixture.route(page, baseURL!);
        await page.goto('/artifacts/' + documentId);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        const draft = content.getByRole('checkbox', { name: /Draft/ });
        const published = content.getByRole('checkbox', { name: /Published/ });
        const preview = page.getByRole('button', { name: 'Preview', exact: true });
        await preview.click();
        await expect(content).toHaveAttribute('contenteditable', 'false');
        await expect(draft).toBeDisabled();
        await expect(published).toBeDisabled();
        await content.getByRole('link', { name: 'Before' }).focus();
        await page.keyboard.press('Tab');
        await expect(content.getByRole('link', { name: 'After' })).toBeFocused();
        await draft.click({ force: true });
        await published.click({ force: true });
        await expect(draft).not.toBeChecked();
        await expect(published).toBeChecked();
        expect(fixture.writes).toHaveLength(0);

        await page.getByRole('button', { name: 'Edit', exact: true }).click();
        await expect(draft).toBeEnabled();
        await expect(published).toBeEnabled();
        await draft.focus();
        await expect(draft).toBeFocused();
        await page.keyboard.press('Space');
        await expect(draft).toBeChecked();
        await saveAndReopen(page, content, fixture);
        await preview.click();
        await expect(draft).toBeDisabled();
        await expect(draft).toBeChecked();
        await expect(published).toBeDisabled();
        await expect(published).toBeChecked();
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
      });
    });
  }
}
