import { expect, test } from '@playwright/test';
import type { AgentResources } from '../src/api-client/index';
import { deferred } from '../src/data/testing/deferred.test-support';
import { recorded } from './agent-startup-fixtures';
import {
  expectCleanEnvironmentFixture,
  openEnvironment,
  saveLayout,
} from './wave2-environment.fixture';

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width} ${theme}`, () => {
      test.use({ viewport: { width, height: width === 1440 ? 900 : 844 }, colorScheme: theme });
      test('separates a reported empty tools list from unreported skills', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            local.sandbox = { ...local.sandbox, nyxid_services: [] };
            local.agent = { ...local.agent, reach: [] };
            await page.route(`**/api/v1/agents/${local.agent.id}/skills`, (route) =>
              route.fulfill({ status: 403, json: { detail: 'Fixture access denied' } }),
            );
          },
        });
        const summary = page.getByRole('region', { name: 'Tools & Skills', exact: true });
        await expect(summary.getByText('Installed skills not reported')).toBeVisible();
        await expect(summary.getByText('No connected tools', { exact: true })).toBeVisible();
        await expect(summary.getByRole('button', { name: 'Open Tools & Skills' })).toHaveCount(1);
        await page.screenshot({ path: info.outputPath('overview-tools-empty.png') });
        await summary.getByRole('button', { name: 'Open Tools & Skills' }).click();
        const tools = page.getByRole('region', { name: 'Connected tools', exact: true });
        await expect(tools.getByText('No connected tools', { exact: true })).toBeVisible();
        await expect(
          tools.getByText('Add a tool to make it available to tasks in this environment.'),
        ).toBeVisible();
        await page.screenshot({ path: info.outputPath('tools-empty.png') });
        const skills = page.getByRole('region', { name: 'Skills by workspace', exact: true });
        await expect(skills.getByText('Installed skills not reported')).toBeVisible();
        await expect(
          skills.getByText('The current list of installed skills is unavailable.'),
        ).toBeVisible();
        await expect(skills.getByRole('button', { name: 'Refresh skill status' })).toBeEnabled();
        await expect(skills.getByRole('button', { name: /^Add skill/ })).toBeDisabled();
        await page.screenshot({ path: info.outputPath('skills-unreported.png') });
        expectCleanEnvironmentFixture(fixture);
      });
      test('combines two unreported capabilities', async ({ page, baseURL }, info) => {
        const agentResult = deferred<void>();
        try {
          const fixture = await openEnvironment(page, baseURL!, theme, {
            entry: 'direct',
            prepare: async (local) => {
              local.sandbox = { ...local.sandbox, nyxid_services: undefined };
              await page.route(`**/api/v1/agents/${local.agent.id}`, async (route) => {
                await agentResult.promise;
                await route.fulfill({ status: 403, json: { detail: 'Fixture access denied' } });
              });
            },
          });
          const summary = page.getByRole('region', { name: 'Tools & Skills', exact: true });
          await expect(
            summary.getByRole('status', { name: 'Loading connected tools' }),
          ).toBeVisible();
          await expect(summary.getByText('Connected tools not reported')).toHaveCount(0);
          await expect(summary.getByRole('button', { name: 'Add tool' })).toBeDisabled();
          await page.getByRole('tab', { name: 'Tools & Skills', exact: true }).click();
          const tools = page.getByRole('region', { name: 'Connected tools', exact: true });
          const loading = tools.getByRole('status', { name: 'Loading connected tools' });
          const unreported = tools.getByText('Connected tools not reported');
          await expect(loading).toBeVisible();
          await expect(unreported).toHaveCount(0);
          const card = await loading.locator('..').elementHandle();
          const skillsHeading = page.getByRole('heading', {
            name: 'Skills by workspace',
            exact: true,
          });
          const before = (await skillsHeading.boundingBox())!.y;
          await page.screenshot({ path: info.outputPath('tools-loading.png') });
          agentResult.resolve();
          await expect(unreported).toBeVisible();
          await expect(loading).toHaveCount(0);
          await expect(tools.getByText('Current connections are unavailable.')).toBeVisible();
          const retry = tools.getByRole('button', { name: 'Try again' });
          await expect(retry).toBeEnabled();
          expect(await retry.evaluate((node, parent) => parent?.contains(node), card)).toBe(true);
          expect(Math.abs((await skillsHeading.boundingBox())!.y - before)).toBeLessThanOrEqual(1);
          const skills = page.getByRole('region', { name: 'Skills by workspace', exact: true });
          await expect(skills.getByText('Installed skills not reported')).toBeVisible();
          await expect(
            skills.getByText('The current list of installed skills is unavailable.'),
          ).toBeVisible();
          await page.screenshot({ path: info.outputPath('tools-unreported.png') });
          await page.getByRole('tab', { name: 'Overview', exact: true }).click();
          await expect(page.getByText('Some tasks could not be loaded.')).toBeVisible();
          await expect(summary.getByText('Tools and skills not reported')).toBeVisible();
          await expect(summary.getByRole('button')).toHaveCount(0);
          await page.screenshot({ path: info.outputPath('overview-unreported.png') });
          expectCleanEnvironmentFixture(fixture);
        } finally {
          agentResult.resolve();
        }
      });

      test('separates unreported tools from a reported empty skills list', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            local.workspace = { ...local.workspace, agents: [], agent_count: 0 };
            local.sandbox = {
              ...local.sandbox,
              nyxid_services: undefined,
              workspaces: [local.workspace],
            };
          },
        });
        const summary = page.getByRole('region', { name: 'Tools & Skills', exact: true });
        await expect(summary.getByText('Connected tools not reported')).toBeVisible();
        await expect(summary.getByText('No skills installed', { exact: true })).toBeVisible();
        await expect(summary.getByRole('button', { name: 'Open Tools & Skills' })).toHaveCount(1);
        const tasks = page.getByRole('region', { name: 'Tasks', exact: true });
        await expect(tasks.getByText('No tasks yet', { exact: true })).toBeVisible();
        await expect(
          tasks.getByText('Tasks started in this environment will appear here.'),
        ).toBeVisible();
        await page.screenshot({ path: info.outputPath('overview-skills-empty.png') });
        expectCleanEnvironmentFixture(fixture);
      });

      test('shows the Overview Tasks state when the list cannot be read', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            await page.route(`**/api/v1/workspaces/${local.workspace.id}`, (route) =>
              route.fulfill({ status: 503, json: { detail: 'Synthetic workspace outage.' } }),
            );
          },
        });
        const tasks = page.getByRole('region', { name: 'Tasks', exact: true });
        await expect(tasks.getByText('Tasks not reported', { exact: true })).toBeVisible();
        await expect(tasks.getByText('A current task list is unavailable.')).toBeVisible();
        await expect(tasks.getByRole('button', { name: 'Try again' })).toBeEnabled();
        await expect(tasks.getByText('No tasks yet', { exact: true })).toHaveCount(0);
        await page.screenshot({ path: info.outputPath('tasks-unreported.png') });
        expectCleanEnvironmentFixture(fixture);
      });

      test('combines empty capabilities and keeps Add skill in the section header', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            local.sandbox = { ...local.sandbox, nyxid_services: [] };
            await page.route(`**/api/v1/agents/${local.agent.id}/skills`, (route) =>
              route.fulfill({ json: { items: [], pending: false, can_install: true } }),
            );
          },
        });
        const open = page.getByRole('button', { name: 'Open Tools & Skills' });
        await expect(open).toBeVisible();
        await expect(page.getByText('No tools or skills yet', { exact: true })).toBeVisible();
        await page.screenshot({ path: info.outputPath('overview-empty.png') });
        await open.click();
        const skills = page.getByRole('region', { name: 'Skills by workspace', exact: true });
        await expect(skills.getByText('No skills installed', { exact: true })).toBeVisible();
        const add = skills.locator(':scope > header').getByRole('button', { name: /^Add skill/ });
        await expect(add).toBeEnabled();
        await page.screenshot({ path: info.outputPath('skills-empty.png') });
        await add.focus();
        await page.keyboard.press('Enter');
        const drawer = page.getByRole('dialog', { name: /^Add skill/ });
        await expect(drawer).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(drawer).toBeHidden();
        await expect(add).toBeFocused();
        expectCleanEnvironmentFixture(fixture);
      });

      test('shows the Machine empty Workspace guidance after the read settles', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            local.sandbox = {
              ...local.sandbox,
              workspaces: [],
              workspace_count: 0,
              worktree_count: 0,
              agent_count: 0,
            };
          },
        });
        await page.getByRole('tab', { name: 'Machine', exact: true }).click();
        const list = page.getByRole('region', { name: 'Workspace list', exact: true });
        await expect(list.getByText('No workspaces yet', { exact: true })).toBeVisible();
        await expect(
          list.getByText('Workspaces in this environment will appear here.'),
        ).toBeVisible();
        await page.screenshot({ path: info.outputPath('workspaces-empty.png') });
        const capture = await saveLayout(page, info.outputPath('workspaces-empty.json'), 'machine');
        expect(capture.cls).toBeLessThanOrEqual(0.01);
        expectCleanEnvironmentFixture(fixture);
      });

      for (const outcome of ['ready', 'unavailable'] as const)
        test(`keeps Machine steady when workspaces become ${outcome}`, async ({
          page,
          baseURL,
        }, info) => {
          const workspaceReady = deferred<void>();
          try {
            const fixture = await openEnvironment(page, baseURL!, theme, {
              entry: 'direct',
              prepare: async (local) => {
                await page.route(
                  new URL(`/api/v1/workspaces/${local.workspace.id}`, baseURL).href,
                  async (route) => {
                    expect(route.request().method()).toBe('GET');
                    await workspaceReady.promise;
                    await route.fulfill(
                      outcome === 'ready'
                        ? { json: local.workspace }
                        : { status: 503, json: { detail: 'Synthetic workspace outage.' } },
                    );
                  },
                );
              },
            });
            await page.getByRole('tab', { name: 'Machine', exact: true }).click();
            const workspaces = page.getByRole('region', { name: 'Workspaces', exact: true });
            const resources = page.getByRole('heading', {
              name: 'Resources & runtime',
              exact: true,
            });
            const reading = page.getByRole('region', { name: 'Sandbox resources', exact: true });
            const loading = workspaces.getByRole('status', { name: 'Loading workspaces' });
            await expect(loading).toBeVisible();
            const rowHeight = width === 1440 ? '64px' : '72px';
            await expect(loading.locator(':scope > div > :first-child')).toHaveCSS(
              'min-block-size',
              rowHeight,
            );
            const card = await loading.locator(':scope > div').elementHandle();
            const before = await resources.boundingBox();
            expect(before).not.toBeNull();
            await expect(
              reading.getByRole('status', { name: 'Getting usage data…' }),
            ).toBeVisible();
            await expect(reading.locator('dd > .skeleton')).toHaveCount(4);
            await page.screenshot({ path: info.outputPath('workspace-opening.png') });
            workspaceReady.resolve();
            const settled =
              outcome === 'ready'
                ? workspaces.getByRole('link', { name: fixture.workspace.path })
                : workspaces.getByRole('button', { name: 'Retry loading workspaces' });
            await expect(settled).toBeVisible();
            const workspaceList = workspaces.getByRole('region', { name: 'Workspace list' });
            await expect(workspaceList.locator(':scope > div > :first-child')).toHaveCSS(
              'min-block-size',
              rowHeight,
            );
            if (outcome === 'ready') {
              const action = workspaces.getByRole('button', { name: /^New agent in / });
              await expect(action).toHaveCSS('height', width === 1440 ? '36px' : '44px');
              const status = (await workspaces.locator('.badge').boundingBox())!;
              expect(status.x + status.width).toBeLessThanOrEqual((await action.boundingBox())!.x);
            } else {
              await expect(workspaceList.getByText('Workspaces not reported')).toBeVisible();
              await expect(
                workspaceList.getByText('A current workspace list is unavailable.'),
              ).toBeVisible();
              await expect(workspaceList.getByText('No workspaces yet')).toHaveCount(0);
            }
            expect(
              await workspaceList
                .locator(':scope > div')
                .evaluate((node, before) => node === before, card),
              'The Workspace card keeps its DOM identity',
            ).toBe(true);
            const after = await resources.boundingBox();
            expect(after).not.toBeNull();
            await page.screenshot({ path: info.outputPath('workspace-ready.png') });
            expect
              .soft(Math.abs(after!.y - before!.y), 'Resources heading drift')
              .toBeLessThanOrEqual(1);
            expectCleanEnvironmentFixture(fixture);
          } finally {
            workspaceReady.resolve();
          }
        });

      for (const { title, runtimeVersion, values, artifact } of [
        {
          title: 'keeps all four Machine cells when readings are not reported',
          runtimeVersion: undefined,
          values: ['Not reported', 'Not reported', 'Not reported', 'Not reported'],
          artifact: 'machine-not-reported',
        },
        {
          title: 'marks only the missing Machine readings as not reported',
          runtimeVersion: '0.14.2',
          values: ['59m', 'Not reported', 'Not reported', '0.14.2'],
          artifact: 'machine-partial',
        },
      ]) {
        test(title, async ({ page, baseURL }, info) => {
          const fixture = await openEnvironment(page, baseURL!, theme, {
            entry: 'direct',
            prepare: async (local) => {
              local.sandbox = { ...local.sandbox, runtime_version: runtimeVersion };
              if (runtimeVersion === undefined) return;
              const reading = recorded<AgentResources>('agents.json', 'agent-resources');
              await page.route(`**/api/v1/agents/${local.agent.id}/resources`, (route) =>
                route.fulfill({
                  json: {
                    ...reading,
                    uptime_ms: 59 * 60_000,
                    cpu_usage_usec: null,
                    memory_bytes_used: null,
                  },
                }),
              );
            },
          });
          await page.getByRole('tab', { name: 'Machine', exact: true }).click();
          const card = page.getByRole('region', { name: 'Sandbox resources' }).locator('dl');
          await expect(card.locator('dd')).toHaveText(values);
          await expect(card.getByRole('progressbar')).toHaveCount(0);
          if (runtimeVersion === undefined)
            await expect(
              page.getByText('Current usage will be available', { exact: false }),
            ).toHaveCount(0);
          const rows = await card
            .locator('dt')
            .evaluateAll(
              (nodes) => new Set(nodes.map((node) => node.getBoundingClientRect().y)).size,
            );
          expect(rows).toBe(width === 1440 ? 1 : 2);
          expect((await card.boundingBox())?.height).toBe(width === 1440 ? 98 : 197);
          await page.screenshot({ path: info.outputPath(`${artifact}.png`) });
          const capture = await saveLayout(page, info.outputPath(`${artifact}.json`), 'machine');
          expect(capture.cls).toBeLessThanOrEqual(0.01);
          expectCleanEnvironmentFixture(fixture);
        });
      }
    });
  }
}
