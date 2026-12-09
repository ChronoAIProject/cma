import { test, expect, type Page } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { setup } from './channel-setup.fixture';
import { expectFocusAndNextTab } from './helpers/ui-contracts';
import { publisherFixture } from './public-journeys.fixture';

async function appearance(
  page: Page,
  width: number,
  theme: 'light' | 'dark',
  motion: 'no-preference' | 'reduce',
) {
  await page.setViewportSize({ width, height: 1000 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: motion });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const motion of ['no-preference', 'reduce'] as const) {
      const variant = `${width}px ${theme} ${motion}`;

      test(`LOCAL quick message removal restores its keyboard sequence at ${variant}`, async ({
        page,
        baseURL,
      }) => {
        await appearance(page, width, theme, motion);
        await publisherFixture(page, baseURL!, 'owner');
        await page.goto('/triggers/manage');
        const next = page.getByRole('button', { name: 'Next', exact: true });
        await next.press('Enter');
        await next.press('Enter');
        const add = page.getByRole('button', { name: 'Add quick message', exact: true });
        const field = (index: number, name: string) =>
          page
            .getByRole('group', { name: `Quick message ${index}`, exact: true })
            .getByLabel(name, { exact: true });
        const remove = (index: number) =>
          page.getByRole('button', { name: `Remove quick message ${index}`, exact: true });
        for (const [index, name] of ['First', 'Second', 'Third', 'Fourth'].entries()) {
          await add.press('Enter');
          await field(index + 1, 'Name').fill(name);
        }
        await remove(1).press('Enter');
        await expect(field(1, 'Name')).toHaveValue('Second');
        await expectFocusAndNextTab(page, field(1, 'Name'), field(1, 'Description'));
        await remove(2).press('Enter');
        await expect(field(2, 'Name')).toHaveValue('Fourth');
        await expectFocusAndNextTab(page, field(2, 'Name'), field(2, 'Description'));
        await remove(2).press('Enter');
        await expectFocusAndNextTab(page, field(1, 'Name'), field(1, 'Description'));
        await remove(1).press('Enter');
        await expectFocusAndNextTab(
          page,
          add,
          page
            .getByRole('group', { name: 'Button label (draft previews)', exact: true })
            .getByRole('radio', { checked: true }),
        );
      });

      test(`LOCAL Gateway StringList removal restores its keyboard sequence at ${variant}`, async ({
        page,
        baseURL,
      }) => {
        await appearance(page, width, theme, motion);
        const writes = await setup(page, baseURL!);
        const list = page.getByRole('group', { name: 'Route IDs', exact: true });
        const add = list.getByRole('button', { name: 'Add Route IDs', exact: true });
        const field = (index: number) =>
          list.getByRole('textbox', { name: `Route IDs ${index}`, exact: true });
        const remove = (index: number) =>
          list.getByRole('button', { name: `Remove Route IDs ${index}`, exact: true });
        await field(1).fill('duplicate-route');
        await add.press('Enter');
        await field(2).fill('duplicate-route');
        await add.press('Enter');
        await field(3).fill('final-route');
        await remove(2).press('Enter');
        await expect(field(2)).toHaveValue('final-route');
        await expectFocusAndNextTab(page, field(2), remove(2));
        await remove(2).press('Enter');
        await expectFocusAndNextTab(page, field(1), remove(1));
        await remove(1).press('Enter');
        await expectFocusAndNextTab(
          page,
          add,
          page.getByRole('textbox', { name: 'Bot ID', exact: true }),
        );
        expect(writes).toEqual([]);
      });

      test(`LOCAL Files cancel and error dismissal restore their keyboard sequence at ${variant}`, async ({
        page,
        baseURL,
      }) => {
        await appearance(page, width, theme, motion);
        const fixture = new LocalAgentV2();
        await fixture.route(page, baseURL!);
        try {
          let refuse = false;
          await page.route('**/api/v1/agents/*/files/tree**', (route) =>
            refuse
              ? route.fulfill({
                  status: 409,
                  json: {
                    code: 'file_runtime_not_ready',
                    detail: 'Files are temporarily unavailable.',
                  },
                })
              : route.fulfill({
                  json: {
                    path: new URL(route.request().url()).searchParams.get('path') ?? '',
                    entries: [],
                  },
                }),
          );
          await page.goto('/agents/agt_contract');
          await page.getByRole('button', { name: 'Show Agent details', exact: true }).click();
          await page.getByRole('button', { name: 'Browse files', exact: true }).click();
          const dialog = page.getByRole('dialog', { name: 'Files', exact: true });
          const newFile = dialog.getByRole('button', { name: 'New file', exact: true });
          const newFolder = dialog.getByRole('button', { name: 'New folder', exact: true });
          const refresh = dialog.getByRole('button', { name: 'Refresh files', exact: true });
          const cancel = dialog.getByRole('button', { name: 'Cancel', exact: true });
          await newFile.press('Enter');
          await cancel.press('Enter');
          await expectFocusAndNextTab(page, newFile, newFolder);
          await newFolder.press('Enter');
          await cancel.press('Enter');
          await expectFocusAndNextTab(
            page,
            newFolder,
            dialog.getByRole('button', { name: 'Upload', exact: true }),
          );

          refuse = true;
          await refresh.press('Enter');
          await dialog
            .getByRole('alert')
            .getByRole('button', { name: 'Dismiss', exact: true })
            .press('Enter');
          await expectFocusAndNextTab(
            page,
            refresh,
            dialog.getByRole('button', { name: 'Sandbox root /home/', exact: true }),
          );
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
}
