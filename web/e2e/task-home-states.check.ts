import { test, expect, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import {
  compactModelGap,
  expectRepositoryTooltip,
  expectTaskToolbarFits,
  expectTaskToolbarFocusClearance,
} from './helpers/task-toolbar';
async function settle(page: Page, width: number) {
  const right = () =>
    page.locator('.frame__center').evaluate((node) => node.getBoundingClientRect().right);
  await expect.poll(right).toBe(width);
  await page.evaluate(() => document.fonts.ready);
}

async function setAppearance(page: Page, width: number, height: number, theme: 'light' | 'dark') {
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
}

async function admitTasks(page: Page, desktop: boolean) {
  await page.route('**/api/v2/ui/task-experience', (route) =>
    route.fulfill({
      json: {
        object: 'cma.ui.task_experience',
        schema_version: 1,
        account_id: 'local-owner',
        capabilities: {
          task_home_admission: true,
          desktop_enable: desktop,
          suggested_followup_admission: false,
          browser_takeover: false,
          replay_presentation: false,
        },
      },
    }),
  );
}

test('LOCAL the New Task composer keeps its 16px top inset at 390px', async ({ page, baseURL }) => {
  await setAppearance(page, 390, 844, 'light');
  await new LocalStartup().route(page, baseURL!);
  await admitTasks(page, false);
  await page.goto('/');

  const composer = page
    .locator('.task-home__composer')
    .filter({ has: page.getByLabel('Your task') });
  await expect(composer).toHaveCSS('padding-top', '16px');
});

test('LOCAL repository tooltip stays closed while the task menu has focus', async ({
  page,
  baseURL,
}) => {
  await setAppearance(page, 1440, 900, 'light');
  await new LocalStartup().route(page, baseURL!);
  await admitTasks(page, false);
  await page.goto('/');

  await page.getByRole('button', { name: 'Add git repo' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add git repo' });
  await dialog.getByLabel('GitHub repository').fill('owner/example');
  await dialog.getByLabel('Repository ref').fill('feature/example');
  await dialog.getByLabel('Repository ref').press('Enter');
  await expect(dialog).toBeHidden();
  const repository = page.getByRole('button', { name: 'owner/example', exact: true });
  const tooltip = page.getByRole('tooltip').filter({ hasText: 'feature/example' });
  await repository.hover();
  await expect(tooltip).toBeVisible();

  await page.getByRole('button', { name: /^Cloud computer/ }).press('Enter');
  await expect(page.getByRole('menuitemradio', { name: 'Cloud computer' })).toBeFocused();
  await expect(tooltip).toBeHidden();

  await page.mouse.move(0, 0);
  await repository.hover();
  await expect(tooltip).toBeHidden();
});

for (const theme of ['light', 'dark'] as const) {
  for (const width of [1440, 390]) {
    test(`LOCAL task home states ${theme} ${width}`, async ({ page, baseURL }, info) => {
      await setAppearance(page, width, width === 390 ? 844 : 900, theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await admitTasks(page, true);
      const task = page.getByRole('textbox', { name: 'Your task' });
      const startTask = page.getByRole('button', { name: 'Start task' });
      const addRepo = page.getByRole('button', { name: 'Add git repo' });
      let outcome: 'running' | 'failed' | 'uncertain' = 'running';
      let writes = 0;
      await page.route('**/api/agent-manager/v1/agents', (route) => {
        writes += 1;
        return outcome === 'uncertain'
          ? route.abort('failed')
          : route.fulfill({ status: 202, json: { id: 'task-home-operation', status: 'queued' } });
      });
      await page.route('**/api/agent-manager/v1/agent-lifecycle/task-home-operation', (route) =>
        route.fulfill({
          json: {
            id: 'task-home-operation',
            status: outcome,
            phase: 'sandbox_ready',
            ...(outcome === 'failed'
              ? { error: 'The cloud computer could not be prepared. Try another task.' }
              : {}),
            events: [],
          },
        }),
      );
      const capture = async (state: string) => {
        const fitsViewport = await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth,
        );
        expect(fitsViewport).toBe(true);
        await page.screenshot({
          path: info.outputPath(`${theme}-${width}-${state}.png`),
          animations: 'disabled',
        });
      };
      const showFeedback = () =>
        page
          .locator('.console__surface')
          .evaluate((node) => {
            node.scrollTop = node.scrollHeight;
            return Math.abs(node.scrollHeight - node.clientHeight - node.scrollTop);
          })
          .then((remaining) => expect(remaining).toBeLessThanOrEqual(1));
      const reset = async () => {
        await page.evaluate(() => sessionStorage.clear());
        await page.goto('/');
        await settle(page, width);
        await expect(addRepo).toBeEnabled();
      };
      await page.addInitScript(() => {
        let cls = 0;
        new PerformanceObserver((entries) => {
          for (const entry of entries.getEntries()) {
            const shift = entry as PerformanceEntry & { value: number; hadRecentInput: boolean };
            if (!shift.hadRecentInput) cls += shift.value;
          }
          document.documentElement.dataset.homeCls = String(cls);
        }).observe({ type: 'layout-shift', buffered: true });
      });
      const paths = ['/openapi.json', '/api/v1/workspaces/wks_route'];
      if (width === 390) paths.reverse();
      const releases = await Promise.all(
        paths.map(async (path) => {
          let resolve!: () => void;
          const promise = new Promise<void>((release) => {
            resolve = release;
          });
          await page.route('**' + path, (route) => promise.then(() => route.fallback()));
          return resolve;
        }),
      );
      await page.goto('/');
      await expect(page.getByText('Loading Home', { exact: true })).toBeVisible();
      await expect(task).toHaveCount(0);
      const settled = page.waitForResponse((response) => response.url().endsWith(paths[0]!));
      releases[0]!();
      await settled;
      await expect(task).toHaveCount(0);
      releases[1]!();
      await expect(task).toBeVisible();
      await expect(page.getByRole('link', { name: 'Help starting a task' })).toHaveCount(0);
      const anchors = () =>
        Promise.all([
          page.locator('.task-home__composer').boundingBox(),
          page.locator('.task-home__footer').boundingBox(),
        ]);
      const beforeHome = await anchors();
      await settle(page, width);
      expect(await anchors()).toEqual(beforeHome);
      expect(beforeHome[1]?.height).toBe(width === 1440 ? 40 : 44);
      const cls = await page.evaluate(() => Number(document.documentElement.dataset.homeCls ?? 0));
      expect(cls).toBeLessThanOrEqual(0.01);
      await info.attach('home-cls', {
        body: JSON.stringify({ head: process.env.GITHUB_SHA, cls }),
      });
      await expect(addRepo).toBeEnabled();
      if (width === 390) {
        const masthead = page.locator('.frame__topbar');
        await expect(masthead).toContainText('New agent');
        await expect(masthead.locator('img')).toHaveCSS('width', '24px');
        const themeButton = masthead.getByRole('button', { name: /^Switch to .* theme$/ });
        for (const scheme of [theme === 'light' ? 'dark' : 'light', theme]) {
          await themeButton.press('Enter');
          await expect(page.locator('html')).toHaveCSS('color-scheme', scheme);
          await expect(themeButton).toBeFocused();
        }
        const composer = page.locator('.task-home__composer');
        const cloud = await composer.getByRole('button', { name: /^Cloud computer/ }).boundingBox();
        const repo = await composer.getByRole('button', { name: 'Add git repo' }).boundingBox();
        const model = await composer
          .getByText('Default model', { exact: true })
          .filter({ visible: true })
          .boundingBox();
        const start = await composer.getByRole('button', { name: 'Start task' }).boundingBox();
        expect(repo!.y).toBe(cloud!.y);
        expect(start!.y).toBe(cloud!.y);
        expect(start!.width).toBe(44);
        expect(start!.height).toBe(44);
        expect(start!.y - (model!.y + model!.height)).toBe(compactModelGap);
        await expect(composer.getByRole('textbox', { name: 'Your task' })).toHaveAttribute(
          'aria-keyshortcuts',
          /^(Meta|Control)\+Enter$/,
        );
      }
      await capture('empty');
      await page.getByRole('button', { name: /^Cloud computer/ }).click();
      await expect(
        page.getByRole('menuitemradio', { name: 'Cloud computer' }),
      ).toHaveAccessibleDescription('Its own Linux machine in the cloud');
      await capture('menu');
      await page.keyboard.press('Escape');
      const toolbar = page.locator('.task-home__footer');
      await addRepo.click();
      const repository = page.getByRole('dialog', { name: 'Add git repo' });
      const repo = repository.getByLabel('GitHub repository');
      await repo.fill('not-a-repository');
      await repo.press('Enter');
      await expect(repo).toHaveAttribute('aria-invalid', 'true');
      await expect(repo).toHaveAccessibleDescription(
        'Enter owner/repository or a github.com repository URL.',
      );
      await capture('dialog-error');
      await repo.fill('owner/project.git/');
      await repository.getByLabel('Repository ref').fill('main');
      await repository.getByRole('button', { name: 'Add repo', exact: true }).click();
      await expect(repository).toHaveCount(0);
      if (width > 600) {
        expect((await toolbar.boundingBox())!.height).toBe(beforeHome[1]!.height);
        expect((await toolbar.boundingBox())!.y).toBe(beforeHome[1]!.y);
        const [cloud, repo] = await Promise.all(
          [0, 1].map((index) => toolbar.getByRole('button').nth(index).boundingBox()),
        );
        expect(cloud!.y + cloud!.height / 2).toBe(repo!.y + repo!.height / 2);
      }
      await capture('repository');
      await task.fill('Research the project and summarize the findings.');
      await startTask.click();
      await expect(page.getByRole('region', { name: 'Original request' })).toBeVisible();
      await expect(
        page.getByRole('heading', { name: 'Getting its cloud computer ready' }),
      ).toBeVisible();
      const details = page.locator('.preparation__details');
      const summary = details.locator('summary');
      const progress = details.getByRole('region', { name: 'Agent provisioning progress' });
      await expect(summary).toHaveText('Setup details');
      await expect(details).toHaveJSProperty('open', false);
      await expect(progress).toHaveCount(0);
      await showFeedback();
      await capture('submitted-preparing');
      await summary.focus();
      await summary.press('Enter');
      await expect(details).toHaveJSProperty('open', true);
      await expect(progress).toBeVisible();
      await showFeedback();
      await capture('submitted-preparing-details');
      await summary.press('Enter');
      await expect(details).toHaveJSProperty('open', false);
      await expect(progress).toBeHidden();
      await expect(summary).toBeFocused();
      expect(writes).toBe(1);
      const taskAlert = page.getByRole('main').getByRole('alert');
      outcome = 'uncertain';
      await reset();
      await task.fill('Keep this exact task if the connection is lost.');
      await startTask.click();
      await expect(page.getByRole('button', { name: 'Recover original task' })).toBeEnabled();
      await showFeedback();
      const preparation = page.getByRole('region', { name: 'Task preparation' });
      await expect(preparation.getByRole('alert')).toHaveText(
        "We couldn't confirm your task was received. Use Recover original task to resend the same request.",
      );
      await capture('uncertain');
      outcome = 'failed';
      await reset();
      await task.fill('Prepare a project summary.');
      await startTask.click();
      await expect(page.getByRole('button', { name: 'Start another task' })).toBeEnabled();
      await showFeedback();
      await expect(
        page.getByText('Task progress and results appear in the conversation.'),
      ).toHaveCount(0);
      await capture('failed');
      await reset();
      await page.getByLabel('Your task').fill('   ');
      await page
        .getByLabel('Your task')
        .evaluate((node: HTMLTextAreaElement) => node.form!.requestSubmit());
      await expect(taskAlert).toHaveText('Describe a task before starting.');
      await showFeedback();
      await capture('validation');
      await page.evaluate(() => sessionStorage.clear());
      await page.goto('/sandboxes/sbx_route');
      await page
        .getByRole('main')
        .getByRole('button', { name: 'More actions', exact: true })
        .click();
      await page.getByRole('menuitem', { name: 'New agent', exact: true }).click();
      const contextual = page.getByRole('dialog', { name: 'New task', exact: true });
      await expect(
        contextual.getByText(`Creating in Sandbox ${boundary.sandbox.name}`, { exact: true }),
      ).toBeVisible();
      await expect(
        contextual.getByRole('region', { name: `New task in Sandbox ${boundary.sandbox.name}` }),
      ).toBeVisible();
      await expect(contextual).not.toContainText(boundary.sandbox.id);
      await expect(
        contextual.getByRole('heading', { name: 'What should your Agent work on?' }),
      ).toHaveCount(0);
      await expect(contextual.getByRole('button', { name: 'Add git repo' })).toBeDisabled();
      const geometry = await contextual.getByLabel('Your task').evaluate((node) => {
        const input = node.getBoundingClientRect();
        const modal = node.closest('[role="dialog"]')!.getBoundingClientRect();
        const panel = node.closest('.task-home__panel')!.getBoundingClientRect();
        return {
          visible:
            input.top >= modal.top && panel.bottom <= modal.bottom && panel.bottom <= innerHeight,
          scroll: node.closest('.modal__body')!.scrollTop,
        };
      });
      expect(geometry).toEqual({ visible: true, scroll: 0 });
      await contextual.getByRole('button', { name: /^Cloud computer/ }).click();
      await expect(
        page.getByRole('menuitemradio', { name: 'Cloud computer' }),
      ).toHaveAccessibleDescription("This Sandbox's existing Linux machine");
      await page.keyboard.press('Escape');
      await capture('contextual');
      expect(writes).toBe(3);
      expect(boundary.writes).toEqual([]);
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  for (const width of [320, 360, 390, 1440]) {
    test(`LOCAL task toolbar fits ${width}px with and without a repository${theme === 'dark' ? ' dark' : ''}`, async ({
      page,
      baseURL,
    }, info) => {
      await setAppearance(page, width, 844, theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await admitTasks(page, false);
      await page.goto('/');
      await settle(page, width);
      const cloud = page.getByRole('button', { name: /^Cloud computer/ });
      const add = page.getByRole('button', { name: 'Add git repo' });
      const task = page.getByLabel('Your task');
      const start = page.getByRole('button', { name: 'Start task' });
      const draft = 'Keep this draft while choosing a repository.';
      await task.fill(draft);
      await expect(add).toBeEnabled();
      await expect(page.locator('.task-home__divider')).toBeVisible();
      const repoName = 'owner/repository-with-a-long-name';
      const repoRef = 'feature/a-long-branch-name';
      const fits = async (state: string, minimum = 3) => {
        const geometry = await expectTaskToolbarFits(page, minimum);
        await info.attach(`${state}-geometry`, {
          body: JSON.stringify(geometry, null, 2),
          contentType: 'application/json',
        });
        await page.screenshot({ path: info.outputPath(`${theme}-${width}-${state}.png`) });
        await expect(task).toHaveValue(draft);
        await expect(start).toBeEnabled();
        return [geometry.composer, geometry.model].map(({ x, y, width, height }) => ({
          x,
          y: y + geometry.scrollTop,
          width,
          height,
        }));
      };
      const before = await fits('without-repository');
      await task.focus();
      await page.keyboard.press('Tab');
      await expect(cloud).toBeFocused();
      await expectTaskToolbarFocusClearance(cloud);
      await page.keyboard.press('Shift+Tab');
      await expect(task).toBeFocused();
      await page.keyboard.press('Tab');
      await start.hover();
      const shortcut = page.getByRole('tooltip').filter({ hasText: 'Start task' });
      await expect(shortcut).toBeVisible();
      await cloud.press('Enter');
      const menu = page.getByRole('menu', { name: 'Run this task on' });
      await expect(menu.getByRole('menuitemradio', { name: 'Cloud computer' })).toBeFocused();
      await expect(shortcut).toBeHidden();
      await page.keyboard.press('Escape');
      await expect(cloud).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(add).toBeFocused();
      await expectTaskToolbarFocusClearance(add);
      await page.keyboard.press('Tab');
      await expect(start).toBeFocused();
      await expect(start).toBeInViewport({ ratio: 1 });
      await expectTaskToolbarFocusClearance(start);
      await page.keyboard.press('Shift+Tab');
      await expect(add).toBeFocused();
      await add.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Add git repo' });
      await dialog.getByLabel('GitHub repository').fill(repoName);
      await dialog.getByLabel('Repository ref').fill(repoRef);
      await dialog.getByLabel('Repository ref').press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(page.locator('.task-home__divider')).toBeHidden();
      const edit = page.getByRole('button', { name: repoName, exact: true });
      await expectTaskToolbarFocusClearance(edit);
      expect(await fits('with-repository', 4)).toEqual(before);
      await expectRepositoryTooltip(page, repoName, repoRef);
      await edit.press('Enter');
      await expect(dialog.getByLabel('GitHub repository')).toHaveValue(
        `https://github.com/${repoName}`,
      );
      await expect(dialog.getByLabel('Repository ref')).toHaveValue(repoRef);
      await page.keyboard.press('Escape');
      await expect(edit).toBeFocused();
      await page.keyboard.press('Tab');
      const remove = page.getByRole('button', { name: 'Remove repository' });
      await expect(remove).toBeFocused();
      await expectTaskToolbarFocusClearance(remove);
      expect(await fits('attached-remove-focus', 4)).toEqual(before);
      await page.keyboard.press('Tab');
      await expectTaskToolbarFocusClearance(start);
      await page.keyboard.press('Shift+Tab');
      await expect(remove).toBeFocused();
      await remove.press('Enter');
      await expect(add).toBeFocused();
      await expect(page.locator('.task-home__divider')).toBeVisible();
      expect(await fits('removed-repository')).toEqual(before);
      await page.route('**/openapi.json', (route) => route.fulfill({ json: {} }));
      await page.reload();
      await settle(page, width);
      await expect(add).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Templates', exact: true })).toHaveCount(0);
      await expect(cloud).toHaveText('Cloud computer');
      expect((await expectTaskToolbarFits(page, 2)).footer.height).toBe(width === 1440 ? 40 : 44);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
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
