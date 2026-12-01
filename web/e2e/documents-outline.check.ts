import { expect, test } from '@playwright/test';
import { LocalDocuments, documentId } from './documents.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width}px ${theme}`, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme: theme });
      test.beforeEach(async ({ page }) => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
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
    });
  }
}
