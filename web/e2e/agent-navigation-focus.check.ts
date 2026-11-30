import { expect, test, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

async function layout(page: Page, width: number, theme: 'light' | 'dark') {
  await page.setViewportSize({ width, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL skip link follows Agent switches at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const first = { ...boundary.agent, title: 'Example Agent A' };
      boundary.agent = first;
      const second = { ...first, id: 'agt_second', title: 'Example Agent B' };
      const summary = boundary.workspace.agents.find(({ id }) => id === first.id)!;
      boundary.otherAgents = [second];
      boundary.workspace = {
        ...boundary.workspace,
        agents: [
          ...boundary.workspace.agents.map((item) =>
            item.id === first.id ? { ...item, title: first.title } : item,
          ),
          { ...summary, id: second.id, title: second.title },
        ],
        agent_count: boundary.workspace.agent_count + 1,
      };
      await boundary.route(page, baseURL!);
      await layout(page, width, theme);
      await page.goto(`/agents/${first.id}`);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      // A marker confirms both switches happen in the same document.
      await page.locator('body').evaluate((body) => body.setAttribute('data-local-navigation', ''));

      const main = page.getByRole('main');
      const skip = page.getByRole('link', { name: 'Skip to main content' });
      const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
      const brand = page.getByRole('link', { name: 'CMA home', exact: true });
      const phone = width === 390;

      for (const [index, agent] of [first, second, first].entries()) {
        if (index > 0) {
          if (phone) await navigation.press('Enter');
          const row = page.getByRole('treeitem', { name: new RegExp(agent.title) });
          await row.press('Enter');
        }
        const path = `/agents/${agent.id}`;
        const target = `${path}#agent-manager-main`;
        await expect(page).toHaveURL(new URL(path, baseURL).href);
        await expect(page).toHaveTitle(new RegExp(agent.title));
        await expect(page.locator('body')).toHaveAttribute('data-local-navigation', '');

        if (phone) await navigation.press('Enter');
        await brand.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(skip).toBeFocused();
        await expect(skip).toHaveAttribute('href', target);
        const copiedURL = await skip.evaluate((link: HTMLAnchorElement) => link.href);
        expect(copiedURL).toBe(new URL(target, baseURL).href);
        await page.keyboard.press('Enter');
        await expect(main).toBeFocused();
        await expect(page).toHaveURL(new URL(path, baseURL).href);
        await page.keyboard.press('Tab');
        await expect(main.locator(':focus')).toBeVisible();
      }
      expect(boundary.errors).toEqual([]);
    });
  }
}
