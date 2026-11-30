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

    test(`LOCAL Files notice dismissal keeps focus at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      let unavailable = true;
      await page.route('**/api/v1/agents/agt_contract/files/tree?*', (route) =>
        unavailable
          ? route.fulfill({
              status: 409,
              json: { code: 'file_runtime_not_ready', detail: 'The Agent runtime is not ready.' },
            })
          : route.fallback(),
      );
      const sha256 = 'a'.repeat(64);
      await page.route('**/api/v1/agents/agt_contract/files/content?*', (route) => {
        const path = new URL(route.request().url()).searchParams.get('path');
        return route.fulfill({ json: { path, size_bytes: 0, sha256, content_base64: '' } });
      });
      await page.route('**/api/v1/agents/agt_contract/files', (route) => {
        expect(route.request().method()).toBe('POST');
        const { path, directory } = route.request().postDataJSON();
        expect(path).toMatch(/(?:^|\/)notes\.txt$/);
        expect(directory).toBe(false);
        return route.fulfill({ json: { path, size_bytes: 0, sha256 } });
      });
      await layout(page, width, theme);
      await page.goto('/agents/agt_contract');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.getByRole('button', { name: 'Show Agent computer', exact: true }).click();
      const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
      await computer.getByRole('tab', { name: 'Files', exact: true }).click();
      const alert = computer
        .getByRole('alert')
        .filter({ hasText: 'The Agent runtime is not ready.' });
      const refresh = computer.getByRole('button', { name: 'Refresh files' });
      await alert.getByRole('button', { name: 'Dismiss' }).press('Enter');
      await expect(alert).toHaveCount(0);
      await expect(refresh).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(computer.getByRole('button', { name: 'Sandbox root /home/' })).toBeFocused();

      unavailable = false;
      await refresh.press('Enter');
      const create = computer.getByRole('button', { name: 'New file' });
      await create.press('Enter');
      const input = computer.getByRole('textbox', { name: 'File name' });
      await input.fill('notes.txt');
      await input.press('Enter');
      const notice = computer.getByRole('status').filter({ hasText: 'File created.' });
      await notice.getByRole('button', { name: 'Dismiss' }).press('Space');
      await expect(notice).toHaveCount(0);
      await expect(refresh).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(create).toBeFocused();
      expect(boundary.errors).toEqual([]);
    });
  }
}
