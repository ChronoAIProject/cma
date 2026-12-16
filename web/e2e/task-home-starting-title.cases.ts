import { test, expect, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

export function registerStartingTaskTitleCases(
  setAppearance: (
    page: Page,
    width: number,
    height: number,
    theme: 'light' | 'dark',
  ) => Promise<void>,
) {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      for (const firstTask of ['absent', 'queued'] as const) {
        test(`LOCAL starting Agent title agrees across crew sidebar and detail at ${width}px ${theme} (${firstTask} first task)`, async ({
          page,
          baseURL,
        }) => {
          await setAppearance(page, width, width === 390 ? 844 : 1000, theme);
          const boundary = new LocalStartup();
          const setTitle = (title?: string) => {
            boundary.agent = {
              ...boundary.agent,
              status: 'starting',
              title,
              first_message:
                firstTask === 'queued'
                  ? { purpose: 'task', state: 'queued', queued_at: localTime }
                  : undefined,
            };
            boundary.workspace = {
              ...boundary.workspace,
              agents: boundary.workspace.agents.map((agent) => ({
                ...agent,
                status: 'starting',
                task_status: 'unknown',
                title,
              })),
            };
          };
          await boundary.route(page, baseURL!);
          async function expectCrewAndSidebar(title: string) {
            const crew = page.getByRole('region', { name: 'Your crew' });
            const card = crew.getByRole('button', { name: `${title}, Preparing`, exact: true });
            await expect(card).toBeVisible();
            await expect(card.locator('strong')).toHaveText(title);
            const show = page.getByRole('button', { name: 'Show navigation', exact: true });
            if (await show.isVisible()) await show.click();
            const tasks = page.getByRole('button', { name: 'Tasks', exact: true });
            await tasks.click();
            const row = page
              .getByRole('treeitem')
              .filter({ has: page.getByRole('link', { name: new RegExp('^' + title) }) });
            await expect(row).toContainText('Preparing');
            await expect(row.locator('.tree-row__name')).toHaveText(title);
            const agentLink = row.getByRole('link', { name: new RegExp('^' + title) });
            await expect(agentLink).toHaveAttribute('href', `/agents/${boundary.agent.id}`);
            return { card, agentLink };
          }
          async function expectDetail(title: string) {
            await expect(page).toHaveURL(new RegExp(`/agents/${boundary.agent.id}$`));
            const preparation = firstTask === 'queued';
            const region = preparation
              ? page.getByRole('region', { name: 'Task preparation' })
              : page;
            await expect(
              region.getByRole('heading', {
                name: title,
                exact: true,
                level: preparation ? 1 : undefined,
              }),
            ).toBeVisible();
            await expect(page).toHaveTitle(`${title} · CMA`);
          }
          for (const title of ['Untitled task', 'Review release notes']) {
            setTitle(title === 'Untitled task' ? undefined : title);
            for (const entry of ['card', 'agentLink'] as const) {
              await page.goto('/agent-manager');
              const targets = await expectCrewAndSidebar(title);
              if (entry === 'card' && width === 390)
                await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
              await targets[entry].click();
              await expectDetail(title);
              if (entry === 'card') {
                await page.reload();
                await expectDetail(title);
              }
            }
          }
          expect(boundary.writes).toEqual([]);
          expect(boundary.errors).toEqual([]);
          expect(boundary.unexpected).toEqual([]);
        });
      }
    }
  }
}
