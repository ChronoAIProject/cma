import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import type { AgentResources } from '../src/api-client/index';
import { deferred } from '../src/data/testing/deferred.test-support';
import {
  contrastOf,
  expectCleanEnvironmentFixture,
  expectStableAnchors,
  installedSkills,
  observeEnvironmentReads,
  openEnvironment,
  openPausedMachine,
  pauseEnvironment,
  saveLayout,
  writeEnvironmentEvidence,
} from './wave2-environment.fixture';
import { recordToolUpdate } from './wave2-tool-update.fixture';

const longTaskTitle = 'Review the complete deployment plan before the scheduled maintenance window';
const tabs = [
  ['overview', 'Overview'],
  ['tools', 'Tools & Skills'],
  ['machine', 'Machine'],
] as const;

async function routeInstalledSkill(page: Page, fixture: LocalStartup, ready?: Promise<void>) {
  await page.route(`**/api/v1/agents/${fixture.agent.id}/skills`, async (route) => {
    await ready;
    await route.fulfill({ json: { items: installedSkills, pending: false, can_install: true } });
  });
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test.describe(`${width} ${theme}`, () => {
      const viewport = { width, height: width === 1440 ? 900 : 844 };
      test.use({ viewport, colorScheme: theme });
      test('holds Overview anchors while workspace and skill reads settle', async ({
        page,
        baseURL,
      }, info) => {
        const workspace = deferred<void>();
        const skills = deferred<void>();
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            if (width === 390) {
              local.workspace = {
                ...local.workspace,
                agents: local.workspace.agents.map((agent) => ({
                  ...agent,
                  owner_title: longTaskTitle,
                })),
              };
            }
            await page.route(`**/api/v1/workspaces/${local.workspace.id}`, async (route) => {
              await workspace.promise;
              await route.fulfill({ json: local.workspace });
            });
            await routeInstalledSkill(page, local, skills.promise);
          },
        });
        try {
          const pendingTasks = page
            .getByRole('region', { name: 'Tasks', exact: true })
            .getByRole('status', { name: 'Loading tasks' });
          await expect(pendingTasks).toBeVisible();
          const lastCompleteFrame = () =>
            page.evaluate(() => {
              const { frames } = window.environmentCapture;
              return frames.map(({ overview }) => overview?.length).lastIndexOf(5);
            });
          await expect.poll(lastCompleteFrame).toBeGreaterThanOrEqual(0);
          const start = await lastCompleteFrame();
          workspace.resolve();
          await expect(pendingTasks).toBeHidden();
          if (width === 390) {
            const task = page.getByRole('link', { name: longTaskTitle, exact: true });
            await expect(task).toBeVisible();
            const dimensions = await task.evaluate((element) => ({
              truncated: element.scrollWidth > element.clientWidth,
              singleLine: element.scrollHeight === element.clientHeight,
              pageFits: document.documentElement.scrollWidth === window.innerWidth,
            }));
            expect(dimensions).toEqual({ truncated: true, singleLine: true, pageFits: true });
          }
          const pendingSkills = page
            .getByRole('region', { name: 'Tools & Skills', exact: true })
            .getByRole('status', { name: 'Loading skills' });
          await expect(pendingSkills).toBeVisible();
          skills.resolve();
          const overview = page.getByRole('tabpanel', { name: 'Overview', exact: true });
          await expect(overview.getByText(installedSkills[0]!.name)).toBeVisible();
          await expect(pendingSkills).toBeHidden();
          await page.evaluate(
            () =>
              new Promise<void>((resolve) =>
                requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
              ),
          );
          const capture = await page.evaluate(() => window.environmentCapture);
          await writeEnvironmentEvidence(info.outputPath('overview-anchors.json'), capture);
          const frames = capture.frames.slice(start);
          const initial = frames[0]?.overview ?? [];
          expect(initial).toHaveLength(5);
          for (const frame of frames) expectStableAnchors('Overview', initial, frame.overview);
          expect(capture.cls, 'Direct Overview CLS').toBeLessThanOrEqual(0.01);
          expectCleanEnvironmentFixture(fixture);
        } finally {
          workspace.resolve();
          skills.resolve();
        }
      });
      test('captures the local Environment route and tab transitions', async ({
        page,
        baseURL,
      }, info) => {
        const readCounts = observeEnvironmentReads(page, baseURL!);
        const fixture = await openEnvironment(page, baseURL!, theme, {
          entry: 'direct',
          prepare: async (local) => {
            local.sandbox = { ...local.sandbox, runtime_version: '0.14.2' };
            await routeInstalledSkill(page, local);
            const reading = recorded<AgentResources>('agents.json', 'agent-resources');
            let elapsed = 0;
            await page.route(`**/api/v1/agents/${local.agent.id}/resources`, (route) => {
              elapsed += 5_000;
              const uptime_ms = reading.uptime_ms + elapsed;
              const cpu_usage_usec = elapsed * 420;
              return route.fulfill({ json: { ...reading, uptime_ms, cpu_usage_usec } });
            });
          },
        });
        const snapshots = [];
        for (const [id, label] of tabs) {
          const tab = page.getByRole('tab', { name: label, exact: true });
          await tab.click();
          await expect(tab).toHaveAttribute('aria-selected', 'true');
          const panel = page.getByRole('tabpanel', { name: label, exact: true });
          await expect(panel).toBeVisible();
          if (id !== 'machine') await expect(panel.getByText('TypeScript')).toBeVisible();
          const more = page.getByRole('button', { name: 'More actions', exact: true });
          const size = width === 1440 ? 36 : 44;
          expect(await more.boundingBox()).toMatchObject({ width: size, height: size });
          expect(
            await page.evaluate(() => document.documentElement.scrollWidth),
          ).toBeLessThanOrEqual(width);
          if (id === 'overview') {
            const tasks = panel.getByRole('region', { name: 'Tasks', exact: true });
            const row = tasks.locator(':scope > div > :has(a)').first();
            await expect(row).toHaveCSS('min-block-size', '64px');
          }
          if (id === 'machine') {
            const resources = page.getByRole('region', { name: 'Sandbox resources' });
            await expect(resources.getByRole('progressbar', { name: 'Memory' })).toBeVisible();
            const cpu = resources.getByRole('progressbar', { name: 'CPU' });
            await expect(cpu).toHaveAttribute('aria-valuenow', '420', { timeout: 10_000 });
            const card = resources.locator(':scope > div').first();
            const labels = card.locator('dt');
            await expect(labels).toHaveText(['Uptime', 'CPU', 'Memory', 'Runtime']);
            const rows = await labels.evaluateAll(
              (nodes) => new Set(nodes.map((node) => node.getBoundingClientRect().y)).size,
            );
            expect(rows).toBe(width === 1440 ? 1 : 2);
            expect((await card.boundingBox())?.height).toBe(width === 1440 ? 100 : 199);
            const heading = page.getByRole('heading', { name: 'Workspaces' });
            await expect(heading).toHaveCSS('font-size', '15px');
          }
          await page.screenshot({
            path: info.outputPath(`2b-environment-${id}-${width}-${theme}.png`),
          });
          const counts = readCounts();
          if (id !== 'machine') expect(counts.machineResources).toBe(0);
          snapshots.push({ tab: id, ...counts });
        }
        const capture = await saveLayout(page, info.outputPath('layout.json'));
        expect(readCounts().installedSkills).toBe(1);
        const reads = { snapshots, total: readCounts() };
        await writeEnvironmentEvidence(info.outputPath('reads.json'), reads);
        expect(capture.cls, 'direct Environment route CLS').toBeLessThanOrEqual(0.01);
        expectCleanEnvironmentFixture(fixture);
      });
      test('records optional tool selection and retries an unconfirmed update', async ({
        page,
        baseURL,
      }, info) => {
        await recordToolUpdate(page, baseURL!, theme, width, info.outputPath.bind(info));
      });

      test('records Overview from accepted Pause to the paused observation', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme, { entry: 'direct' });
        const stem = `2b-environment-overview-pause-${width}-${theme}`;
        await page.screenshot({ path: info.outputPath(`${stem}-running.png`) });
        const settlePause = await pauseEnvironment(page, fixture);
        await page.screenshot({ path: info.outputPath(`${stem}-pausing.png`) });
        settlePause();
        await expect(page.getByRole('button', { name: 'Resume', exact: true })).toBeEnabled();
        await expect(
          page
            .getByRole('list', { name: 'Current notifications' })
            .getByText('Sandbox paused.', { exact: true }),
        ).toBeVisible();
        await page.screenshot({ path: info.outputPath(`${stem}-paused.png`) });
        const capture = await saveLayout(page, info.outputPath(`${stem}.json`), 'overview');
        expect(capture.cls, 'Direct Overview pause CLS').toBeLessThanOrEqual(0.01);
        expectCleanEnvironmentFixture(fixture);
      });

      test('records Machine resources from paused through unavailable to live', async ({
        page,
        baseURL,
      }, info) => {
        const readCounts = observeEnvironmentReads(page, baseURL!);
        const machine = await openPausedMachine(page, baseURL!, theme);
        const tab = page.getByRole('tab', { name: 'Machine', exact: true });
        const resources = page.getByRole('region', { name: 'Sandbox resources' });
        const grid = resources.locator('dl[aria-label="Resources"]');
        const placeholders = grid.locator('dd > .skeleton');
        const resume = page.getByRole('button', { name: 'Resume', exact: true });
        const stem = `2b-environment-machine-recovery-${width}-${theme}`;
        const still = (state: string) =>
          page.screenshot({ path: info.outputPath(`${stem}-${state}.png`) });

        await tab.click();
        await expect(grid.locator('dd')).toHaveText(['Paused', 'Paused', 'Paused', 'Paused']);
        await expect(resources.getByRole('progressbar')).toHaveCount(0);
        const pausedHeight = (await grid.boundingBox())!.height;
        await still('paused');
        expect(machine.reads()).toBe(0);
        const paused = readCounts();

        await resume.click();
        await expect.poll(machine.revives).toBe(1);
        await expect.poll(machine.reads).toBe(1);
        await expect(grid).toHaveAttribute('aria-busy', 'true');
        await expect(placeholders).toHaveCount(4);
        const loadingHeight = (await grid.boundingBox())!.height;
        expect(Math.abs(loadingHeight - pausedHeight)).toBeLessThanOrEqual(1);
        await still('loading');
        machine.releaseFirstRead();
        await expect(resources.getByText(/Usage readings are unavailable/)).toBeVisible({
          timeout: 12_000,
        });
        await expect(grid).toHaveAttribute('aria-busy', 'false');
        expect(Math.abs((await grid.boundingBox())!.height - loadingHeight)).toBeLessThanOrEqual(1);
        await expect(resources.getByRole('progressbar')).toHaveCount(0);
        await still('unavailable');

        machine.recover();
        await page.getByRole('tab', { name: 'Overview', exact: true }).click();
        await tab.click();
        await expect(resources.getByRole('progressbar', { name: 'Memory' })).toBeVisible();
        expect(Math.abs((await grid.boundingBox())!.height - loadingHeight)).toBeLessThanOrEqual(1);
        await still('live');
        const capture = await saveLayout(page, info.outputPath(`${stem}.json`), 'machine');
        expect(capture.cls, 'Direct Machine recovery CLS').toBeLessThanOrEqual(0.01);
        const live = readCounts();
        expect(live.machineResources).toBeGreaterThan(paused.machineResources);
        await page.getByRole('tab', { name: 'Overview', exact: true }).click();
        const afterLeaving = readCounts();
        // Live readings refresh every five seconds while Machine is visible.
        await page.waitForTimeout(6_000);
        const overview = readCounts();
        const reads = { paused, live, afterLeaving, overview };
        await writeEnvironmentEvidence(info.outputPath('reads.json'), reads);
        expect(overview.machineResources).toBe(afterLeaving.machineResources);
        expect(machine.revives()).toBe(1);
        expectCleanEnvironmentFixture(machine.fixture);
      });

      test('measures contrast on Environment tabs and lifecycle actions', async ({
        page,
        baseURL,
      }, info) => {
        const fixture = await openEnvironment(page, baseURL!, theme);
        const overview = page.getByRole('tab', { name: 'Overview', exact: true });
        const tools = page.getByRole('tab', { name: 'Tools & Skills', exact: true });
        const pause = page.getByRole('button', { name: 'Pause', exact: true });
        const more = page.getByRole('button', { name: 'More actions' });
        const readings = {
          selectedTab: await contrastOf(overview),
          inactiveTab: await contrastOf(tools),
          restingPause: await contrastOf(pause),
        };
        await pause.hover();
        const hoveredPause = await contrastOf(pause);
        await page.mouse.down();
        const activePause = await contrastOf(pause);
        // Release away from the action so measuring :active does not submit Pause.
        await page.mouse.move(0, 0);
        await page.mouse.up();
        await page.keyboard.press('Tab');
        await pause.focus();
        const focusedPause = await contrastOf(pause);
        await page.screenshot({ path: info.outputPath('focused-pause.png') });
        await more.focus();
        const focusedMore = await contrastOf(more);
        await page.screenshot({ path: info.outputPath('focused-more-actions.png') });
        await overview.focus();
        await overview.press('ArrowRight');
        await expect(tools).toBeFocused();
        const focusedTab = await contrastOf(tools);
        await page.screenshot({ path: info.outputPath('focused-tab.png') });
        await overview.click();
        await pauseEnvironment(page, fixture);
        await expect(pause).toBeDisabled();
        const pendingPause = await contrastOf(pause);
        await writeEnvironmentEvidence(info.outputPath('contrast.json'), {
          width,
          theme,
          ...readings,
          hoveredPause,
          activePause,
          focusedPause,
          focusedMore,
          focusedTab,
          pendingPause,
        });
        for (const reading of [
          ...Object.values(readings),
          hoveredPause,
          activePause,
          pendingPause,
        ]) {
          expect(reading.text).toBeGreaterThanOrEqual(4.5);
        }
        expect(hoveredPause.hovered).toBe(true);
        expect(activePause.active).toBe(true);
        expect(readings.selectedTab.restingEdge).toBeGreaterThanOrEqual(3);
        for (const reading of [focusedPause, focusedMore, focusedTab]) {
          expect(reading.focusVisible).toBe(true);
          expect(reading.outline.width).toBe('2px');
          expect(reading.outline.offset).toBe('2px');
          expect(reading.outline.contrast).toBeGreaterThanOrEqual(3);
        }
        expectCleanEnvironmentFixture(fixture);
      });
    });
  }
}

for (const [id] of tabs)
  for (const status of [401, 403, 404, 410, 503]) {
    test(`holds ${id} behind Sandbox access when the check returns ${status}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      const read = `/api/v1/sandboxes/${fixture.sandbox.id}`;
      const access = `/api/v1/resource-access/sandbox/${fixture.sandbox.id}`;
      const diagnostic = 'Synthetic diagnostic from the access service.';
      const children: string[] = [];
      page.on('request', (request) => {
        const { pathname } = new URL(request.url());
        if (
          pathname.startsWith(`${read}/`) ||
          pathname === `/api/v1/workspaces/${fixture.workspace.id}`
        )
          children.push(pathname);
      });
      const decision = deferred<void>();
      await fixture.route(page, baseURL!);
      await page.route(
        (url) => url.origin === baseURL && [read, access].includes(url.pathname),
        async (route) => {
          expect(route.request().method()).toBe('GET');
          await decision.promise;
          await route.fulfill({
            status,
            contentType: 'application/problem+json',
            json: { status, detail: diagnostic },
          });
        },
      );
      await page.goto(`/sandboxes/${fixture.sandbox.id}?tab=${id}`);
      const main = page.getByRole('main');
      const sections = main.getByRole('tablist', { name: 'Environment sections' });
      try {
        await expect(main.getByRole('heading', { name: 'Opening Sandbox' })).toBeVisible();
        await expect(sections).toHaveCount(0);
        expect(children).toEqual([]);
      } finally {
        decision.resolve();
      }
      const heading = status === 401 ? 'Sign in required' : 'Sandbox unavailable';
      const action =
        status === 401
          ? 'Sign in'
          : status === 503
            ? 'Retry environment check'
            : 'Check Sandbox access';
      await expect(main.getByRole('heading', { name: heading })).toBeVisible();
      const retry = main.getByRole('button', { name: action, exact: true });
      await expect(retry).toBeVisible();
      if (status === 503) {
        await page.setViewportSize({ width: 390, height: 844 });
        await expect(retry).toBeVisible();
        expect((await retry.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(44);
      }
      await expect(sections).toHaveCount(0);
      await expect(main.getByRole('button', { name: 'Pause', exact: true })).toHaveCount(0);
      await expect(main.getByText(diagnostic)).toHaveCount(0);
      expect(children).toEqual([]);
      expectCleanEnvironmentFixture(fixture);
    });
  }

test('keeps the recovery stage readable when reduced motion is requested at 390', async ({
  page,
  baseURL,
}, info) => {
  const fixture = await openEnvironment(page, baseURL!, 'dark', {
    entry: 'direct',
    prepare: async (local) => {
      local.sandbox = {
        ...local.sandbox,
        status: 'reviving',
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          operation: { op_id: 'local-resume', op_kind: 'revive_sandbox', phase: 'executing' },
        },
      };
    },
  });
  const recovery = page.getByRole('region', { name: 'Sandbox recovery', exact: true });
  const stage = recovery.getByText('Operation in progress', { exact: true });
  await expect(stage).toBeVisible();
  await expect(stage).not.toHaveCSS('animation-name', 'none');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(stage).toHaveCSS('animation-name', 'none');
  await expect(stage).toBeVisible();
  await expect(recovery.getByRole('status')).toHaveText('Resuming — this can take a few minutes');
  await page.screenshot({ path: info.outputPath('2b-environment-recovery-390-dark-reduced.png') });
  expectCleanEnvironmentFixture(fixture);
});
