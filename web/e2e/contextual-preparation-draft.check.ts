import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { taskAdmission } from './resource-lifecycle.fixture';

for (const width of [390, 1440]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const target of ['Sandbox', 'Workspace']) {
      test(`Preparation in a ${target} keeps Send on the right at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), theme);
        const fixture = new LocalStartup();
        await fixture.route(page, baseURL!);
        await taskAdmission(page);
        await page.route('**/api/agent-manager/v1/agents', (route) => {
          expect(route.request().method()).toBe('POST');
          return route.fulfill({ status: 202, json: { id: 'fixture-task', status: 'queued' } });
        });
        await page.route('**/api/agent-manager/v1/agent-lifecycle/fixture-task', (route) =>
          route.fulfill({
            json: { id: 'fixture-task', status: 'queued', phase: 'sandbox_runtime', events: [] },
          }),
        );

        await page.goto(`/sandboxes/${fixture.sandbox.id}`);
        if (target === 'Sandbox') {
          await page
            .getByRole('main')
            .getByRole('button', { name: 'More actions', exact: true })
            .click();
          await page.getByRole('menuitem', { name: 'New agent', exact: true }).click();
        } else {
          await page.getByRole('tab', { name: 'Machine', exact: true }).click();
          await page
            .getByRole('button', { name: `New agent in ${fixture.workspace.name}`, exact: true })
            .click();
        }
        const dialog = page.getByRole('dialog', { name: 'New task', exact: true });
        await dialog.getByRole('textbox', { name: 'Your task' }).fill('Review the sample plan.');
        await dialog.getByRole('button', { name: 'Start task', exact: true }).click();
        const draft = dialog.locator('[data-preparation-composer]');
        const send = draft.getByRole('button', { name: 'Send', exact: true });
        await expect(draft.getByRole('textbox', { name: 'Follow-up message' })).toBeVisible();
        await expect(send).toBeDisabled();
        const card = await draft.boundingBox();
        const button = await send.boundingBox();
        const notice = await draft
          .getByText('Sending opens when the cloud computer is ready.')
          .boundingBox();
        expect(card).not.toBeNull();
        expect(button).not.toBeNull();
        expect(notice).not.toBeNull();
        expect(button!.x).toBeGreaterThan(card!.x + card!.width / 2);
        expect(button!.x + button!.width).toBeLessThan(card!.x + card!.width);
        expect(button!.y).toBeLessThan(notice!.y + notice!.height);
        expect(button!.y + button!.height).toBeGreaterThan(notice!.y);
        await page.screenshot({ path: info.outputPath('context.png') });
      });
    }
  }
}
