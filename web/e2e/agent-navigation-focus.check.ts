import { expect, test, type Page } from '@playwright/test';
import { expectRouteSurface } from './route-surface';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalDocuments, documentId } from './documents.fixture';
import { ADMIN_CAPABILITIES } from './operations-a11y-copy.fixture';

async function layout(page: Page, width: number, theme: 'light' | 'dark') {
  await page.setViewportSize({ width, height: 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const entry of ['direct', 'triggers', 'artifact'] as const) {
      test(`LOCAL skip link follows ${entry} Agent navigation at ${width}px in ${theme}`, async ({
        page,
        baseURL,
        browserName,
      }) => {
        const documents = new LocalDocuments();
        const boundary = documents.boundary;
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
        await documents.route(page, baseURL!);
        if (entry !== 'direct') {
          await page.route('**/auth/session', (route) =>
            route.fulfill({
              json: {
                authenticated: true,
                subject: 'local-owner',
                capabilities: [...ADMIN_CAPABILITIES, 'publish_triggers'],
              },
            }),
          );
          await page.route('**/api/v1/triggers', (route) => route.fulfill({ json: { items: [] } }));
        }
        await layout(page, width, theme);
        const entryPath =
          entry === 'triggers'
            ? '/triggers/manage'
            : entry === 'artifact'
              ? `/artifacts/${documentId}`
              : `/agents/${first.id}`;
        await page.goto(entryPath);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        // A marker confirms both switches happen in the same document.
        await page
          .locator('body')
          .evaluate((body) => body.setAttribute('data-local-navigation', ''));

        const main = page.getByRole('main');
        const skip = page.getByRole('link', { name: 'Skip to main content' });
        const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
        const brand = page.getByRole('link', { name: 'CMA home', exact: true });
        const phone = width === 390;
        const ax =
          browserName === 'chromium' ? await page.context().newCDPSession(page) : undefined;
        await ax?.send('Accessibility.enable');
        const axURL = async () => {
          const { nodes } = (await ax?.send('Accessibility.getFullAXTree')) ?? { nodes: [] };
          return nodes
            .find(
              (node) => node.role?.value === 'link' && node.name?.value === 'Skip to main content',
            )
            ?.properties?.find((property) => property.name === 'url')?.value.value;
        };
        if (entry !== 'direct') {
          if (phone) await navigation.press('Enter');
          await expectRouteSurface(page, {
            path: entryPath,
            title: 'ChronoAI Managed Agent (CMA)',
            mainId: 'agent-manager-main',
            current: { role: 'link', name: entry === 'triggers' ? 'Triggers' : 'Artifacts' },
          });
          await expect(skip).toHaveAttribute('href');
          if (ax)
            await expect.poll(axURL).toBe(new URL(`${entryPath}#agent-manager-main`, baseURL).href);
        }

        for (const [index, agent] of [first, second, first].entries()) {
          const navigating = index > 0 || entry !== 'direct';
          // Desktop keeps the shell mounted. The old URL must leave with its link.
          const previousLink = navigating && !phone ? await skip.elementHandle() : undefined;
          if (navigating) {
            if (phone && index > 0) await navigation.press('Enter');
            const row = page.getByRole('treeitem', { name: new RegExp(agent.title) });
            await row.press('Enter');
          }
          const path = `/agents/${agent.id}`;
          const target = `${path}#agent-manager-main`;
          await expectRouteSurface(page, {
            path,
            title: new RegExp(agent.title),
            mainId: 'agent-manager-main',
          });
          await expect(page.locator('body')).toHaveAttribute('data-local-navigation', '');
          if (previousLink) {
            expect(await previousLink.evaluate((link) => link.isConnected)).toBe(false);
            await previousLink.dispose();
          }

          if (phone) await navigation.press('Enter');
          await brand.focus();
          await page.keyboard.press('Shift+Tab');
          await expect(skip).toBeFocused();
          await expect(skip).toHaveAttribute('href', target);
          const copiedURL = await skip.evaluate((link: HTMLAnchorElement) => link.href);
          expect(copiedURL).toBe(new URL(target, baseURL).href);
          if (ax) await expect.poll(axURL).toBe(copiedURL);
          await page.keyboard.press('Enter');
          await expect(main).toBeFocused();
          await expect(page).toHaveURL(new URL(path, baseURL).href);
          await page.keyboard.press('Tab');
          await expect(main.locator(':focus')).toBeVisible();
        }
        await ax?.detach();
        expect(boundary.errors).toEqual([]);
      });
    }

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

test('LOCAL a missing route replaces the previous title and survives history and reload', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.goto('/agents/agt_contract');
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeVisible();
  await page.goto('/missing-example');
  const missing = async () => {
    const { skip, main } = await expectRouteSurface(page, {
      path: '/missing-example',
      title: 'Page not found · CMA',
      mainId: 'agent-manager-main',
    });
    await expect(main.getByRole('heading', { name: 'Page not found' })).toBeFocused();
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveCount(0);
    await expect(skip).toHaveAttribute('href', '/missing-example#agent-manager-main');
    await skip.press('Enter');
    await expect(main).toBeFocused();
  };
  await missing();
  await page.reload();
  await missing();
  await page.goBack();
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeVisible();
  await page.goForward();
  await expect(page.getByRole('heading', { name: 'Page not found' })).toBeVisible();
  expect(boundary.errors).toEqual([]);
});
