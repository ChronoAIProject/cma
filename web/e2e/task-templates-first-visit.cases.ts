import { expect, test } from '@playwright/test';
import { selectHomeTemplate } from './home-simplification.fixture';
import { cases, fixture, settle } from './task-templates.fixture';

export function registerFirstVisitTemplateCases() {
  for (const width of [390, 1440]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL first visit keeps the composer visible with template drafts at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const { boundary, writes } = await fixture(page, baseURL!);
        await page.route(/\/api\/v1\/(sandboxes|agents)(\?.*)?$/, (route) =>
          route.fulfill({ json: { items: [] } }),
        );
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
        await page.goto('/agent-manager');
        await settle(page);
        const heading = page.getByRole('heading', { name: 'Give it a job.', exact: true });
        await expect(heading).toBeVisible();
        const composer = page.getByRole('textbox', { name: 'Your task', exact: true });
        const start = page.getByRole('button', { name: 'Start task', exact: true });
        const resume = page.getByRole('button', { name: /^Resume .*template/ });
        const leave = page.getByRole('button', {
          name: 'Write a task without a template',
          exact: true,
        });
        await expect(composer).toBeVisible();
        const originalTop = await composer.evaluate((element) => element.getBoundingClientRect().y);

        for (const { name } of cases) await selectHomeTemplate(page, name);
        await leave.click();
        await page.reload();
        await settle(page);
        await expect(heading).toBeVisible();
        await expect(resume).toHaveCount(0);
        await expect(start).toBeInViewport({ ratio: 1 });
        const emptyTop = await composer.evaluate((element) => element.getBoundingClientRect().y);
        expect(Math.abs(emptyTop - originalTop)).toBeLessThanOrEqual(1);
        await page.screenshot({ path: info.outputPath('empty-refresh.png') });

        for (const { name, fields } of cases) {
          const [field, value] = fields[0];
          await selectHomeTemplate(page, name);
          await page.getByRole('textbox', { name: field, exact: true }).fill(value);
        }
        await leave.click();
        await page.getByRole('button', { name: 'Switch and keep draft', exact: true }).click();
        await page.reload();
        await settle(page);
        await expect(composer).toBeInViewport({ ratio: 1 });
        await expect(start).toBeInViewport({ ratio: 1 });
        await expect(resume).toHaveCount(1);
        const picker = page.getByRole('button', { name: 'Resume template draft', exact: true });
        await picker.press('Enter');
        const menu = page.getByRole('menu', { name: 'Saved template drafts', exact: true });
        await expect(menu.getByRole('menuitem')).toHaveCount(5);
        await expect(start).toBeInViewport({ ratio: 1 });
        await page.screenshot({ path: info.outputPath('saved-template-menu.png') });
        await menu.getByRole('menuitem', { name: 'Write a document', exact: true }).press('Enter');
        await expect(
          page.getByRole('textbox', { name: 'Document type', exact: true }),
        ).toBeFocused();
        const draftField = page.getByRole('textbox', { name: 'Document type', exact: true });
        await expect(draftField).toHaveValue('report');
        await draftField.fill('');
        await leave.click();
        await expect(page.getByRole('dialog')).toHaveCount(0);
        await picker.click();
        await expect(menu.getByRole('menuitem')).toHaveCount(4);
        await expect(menu.getByRole('menuitem', { name: 'Write a document' })).toHaveCount(0);
        expect(writes).toEqual([]);
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      });
    }
  }
}
