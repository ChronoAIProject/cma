import { expect, test } from '@playwright/test';
import type { Editor } from '@tiptap/core';
import { LocalDocuments, documentId } from './documents.fixture';

const outlineMarkdown =
  '# Outline fixture\n\n[Early link](https://example.test/early)\n\n' +
  'Notes before the destination.\n\n'.repeat(30) +
  '## Destination\n\n[Destination link](https://example.test/destination)\n\n' +
  'Notes after the destination.\n\n'.repeat(20);

function collapsedSection(title: string, content: string) {
  return `:::details {open=false}\n\n:::detailsSummary\n\n${title}\n\n:::\n\n:::detailsContent\n\n${content}\n\n:::\n\n:::`;
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test.beforeEach(async ({ page }) => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      });

      test('LOCAL a collapsed outline destination keeps focus after the editable view updates', async ({
        page,
        baseURL,
      }) => {
        const cdp = await page.context().newCDPSession(page);
        try {
          await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
          const fixture = new LocalDocuments();
          fixture.markdown = [
            '# Outline fixture',
            collapsedSection(
              'Outer details',
              collapsedSection(
                'Inner details',
                '## Destination\n\n[Next link](https://example.test)',
              ),
            ),
            collapsedSection('Other details', '## Unrelated heading'),
          ].join('\n\n');
          await fixture.route(page, baseURL!);
          await page.goto(`/artifacts/${documentId}`);
          const content = page.getByRole('textbox', { name: 'Document content' });
          const heading = content.getByRole('heading', { name: 'Destination', exact: true });
          await expect(content).toBeEditable();
          await expect(heading).toBeHidden();
          await page.getByRole('button', { name: 'On this page', exact: true }).press('Enter');
          const outline = page.getByRole('navigation', { name: 'On this page' });
          await outline.getByRole('button', { name: 'Destination', exact: true }).press('Enter');
          await expect(heading).toBeInViewport();
          await page.evaluate(
            () =>
              new Promise<void>((resolve) =>
                requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
              ),
          );
          await expect(heading).toBeFocused();
          await expect(content.getByRole('heading', { name: 'Unrelated heading' })).toBeHidden();
          await page.keyboard.press('Tab');
          await expect(content.getByRole('link', { name: 'Next link' })).toBeFocused();
          expect(fixture.writes).toEqual([]);
        } finally {
          await cdp.detach();
        }
      });

      test('LOCAL the complete outline moves Tab to the chosen preview section', async ({
        page,
        baseURL,
      }) => {
        const fixture = new LocalDocuments();
        fixture.markdown = Array.from(
          { length: 66 },
          (_, index) =>
            `## Section ${index + 1}\n\n[Link in section ${index + 1}](https://example.test/section-${index + 1})`,
        ).join('\n\n');
        await fixture.route(page, baseURL!);
        await page.goto(`/artifacts/${documentId}`);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await page.getByRole('button', { name: 'Preview', exact: true }).click();

        const toggle = page.getByRole('button', { name: 'On this page', exact: true });
        const outline = page.getByRole('navigation', { name: 'On this page' });
        const content = page.getByRole('textbox', { name: 'Document content', exact: true });
        await toggle.press('Enter');
        await expect(outline.getByRole('button')).toHaveCount(66);
        await toggle.press('Enter');
        await expect(outline).toBeHidden();
        await toggle.press('Enter');
        await expect(outline.getByRole('button')).toHaveCount(66);

        for (const section of [65, 66]) {
          await outline
            .getByRole('button', { name: `Section ${section}`, exact: true })
            .press('Enter');
          const heading = content.getByRole('heading', { name: `Section ${section}`, exact: true });
          await expect(heading).toBeFocused();
          await expect(heading).toBeInViewport();
          await page.keyboard.press('Tab');
          await expect(
            content.getByRole('link', { name: `Link in section ${section}` }),
          ).toBeFocused();
        }
        expect(fixture.writes).toEqual([]);
      });

      for (const mode of ['Edit', 'Preview', 'Reading'] as const) {
        test(`LOCAL the outline keeps the keyboard at the destination in ${mode}`, async ({
          page,
          baseURL,
        }) => {
          const fixture = new LocalDocuments();
          fixture.markdown = outlineMarkdown;
          if (mode === 'Reading') fixture.document.access = 'read';
          await fixture.route(page, baseURL!);
          await page.goto(`/artifacts/${documentId}`);
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          const content = page.getByRole('textbox', { name: 'Document content', exact: true });
          const heading = content.getByRole('heading', { name: /^Destination/ });
          if (mode !== 'Reading') {
            const firstHeading = content.getByRole('heading', { name: 'Outline fixture' });
            await firstHeading.click();
            await page.keyboard.insertText(' updated ');
            await expect(page.getByText('Unsaved changes', { exact: true })).toBeVisible();
          }
          if (mode === 'Preview')
            await page.getByRole('button', { name: 'Preview' }).press('Enter');
          await expect(content).toHaveAttribute('contenteditable', String(mode === 'Edit'));

          const outline = page.getByRole('navigation', { name: 'On this page' });
          await page.getByRole('button', { name: 'On this page', exact: true }).press('Enter');
          const jump = outline.getByRole('button', { name: 'Destination', exact: true });
          for (let attempt = 0; attempt < 2; attempt++) {
            await jump.press('Enter');
            await expect(heading).toBeFocused();
            await expect(heading).toBeInViewport();
            if (mode === 'Edit' && attempt === 0) {
              // A queued document transaction can replace a heading's DOM
              // after the outline has focused it.
              await heading.evaluate((node) => {
                const root = node.closest('[aria-label="Document content"]') as HTMLElement & {
                  editor: Editor;
                };
                const { view } = root.editor;
                const position = view.posAtDOM(node, 0) - 1;
                view.dispatch(view.state.tr.setNodeMarkup(position, undefined, { level: 3 }));
              });
              await expect(heading).toHaveJSProperty('tagName', 'H3');
              await expect(heading).toBeFocused();
            }
            await page.keyboard.press('Tab');
            await expect(content.getByRole('link', { name: 'Destination link' })).toBeFocused();
          }
          expect(fixture.writes).toEqual([]);
          expect(fixture.boundary.unexpected).toEqual([]);
        });
      }
    });
  }
}
