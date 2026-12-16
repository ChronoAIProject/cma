import { test, expect } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { emulateHidden } from './fe-auth-reads.fixture';
import { checkHeldHomeReply, previewCases } from './task-home-reply-preview.fixture';

type CapacityMeasurement = { cls: number; drift: number; anchors: string[] };
const capacityDraft = 'Keep this task while checking capacity.';
const capacityAnchors = {
  composer: '.task-home__composer',
  footer: '.task-home__footer',
  templates: '.task-home__templates',
  crew: '.task-crew',
  help: '[data-task-home] > .task-help-link',
};

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const outcome of ['ample', 'near', 'full', 'error'] as const) {
      test(`LOCAL first capacity settlement ${outcome} ${width} ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({
          colorScheme: theme,
          reducedMotion: outcome === 'ample' ? 'no-preference' : 'reduce',
        });
        await page.addInitScript(
          ({ theme, selectors, draft }) => {
            localStorage.setItem('cma:appearance', theme);
            const draftScope = JSON.stringify([location.origin, 'local-owner', null, null]);
            sessionStorage.setItem(
              'cma:task-draft:' + draftScope,
              JSON.stringify({ version: 1, text: draft }),
            );
            const first = new Map<string, number[]>();
            const measurement: CapacityMeasurement = { cls: 0, drift: 0, anchors: [] };
            const observeShifts = (entries: PerformanceEntry[]) => {
              for (const entry of entries) {
                const shift = entry as PerformanceEntry & {
                  hadRecentInput: boolean;
                  value: number;
                };
                if (!shift.hadRecentInput) measurement.cls += shift.value;
              }
            };
            const observer = new PerformanceObserver((entries) =>
              observeShifts(entries.getEntries()),
            );
            observer.observe({ type: 'layout-shift', buffered: true });
            const sample = () => {
              for (const [name, selector] of Object.entries(selectors)) {
                const element = document.querySelector(selector);
                if (!element?.getClientRects().length) continue;
                const { x, y, width, height } = element.getBoundingClientRect();
                const before = first.get(name);
                const rect = [x, y, width, height];
                if (before) {
                  const drift = Math.max(
                    ...rect.map((value, index) => Math.abs(value - before[index]!)),
                  );
                  measurement.drift = Math.max(measurement.drift, drift);
                } else {
                  first.set(name, rect);
                  measurement.anchors.push(name);
                }
              }
              requestAnimationFrame(sample);
            };
            requestAnimationFrame(sample);
            Object.assign(window, {
              readCapacityMeasurement: () => {
                observeShifts(observer.takeRecords());
                return measurement;
              },
            });
          },
          { theme, selectors: capacityAnchors, draft: capacityDraft },
        );
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await page.route('**/api/v2/ui/task-experience', (route) =>
          route.fulfill({
            json: {
              object: 'cma.ui.task_experience',
              schema_version: 1,
              account_id: 'local-owner',
              capabilities: {
                task_home_admission: true,
                desktop_enable: false,
                suggested_followup_admission: false,
                browser_takeover: false,
                replay_presentation: false,
              },
            },
          }),
        );
        let reads = 0;
        let release!: () => void;
        const held = new Promise<void>((resolve) => {
          release = resolve;
        });
        await page.route('**/api/v1/sandboxes/capacity', async (route) => {
          reads += 1;
          if (reads > 1) return route.fallback();
          await held;
          if (outcome === 'error')
            return route.fulfill({ status: 503, json: { code: 'unavailable' } });
          const available = outcome === 'ample' ? 9 : outcome === 'near' ? 1 : 0;
          return route.fulfill({
            json: {
              resource: 'sandbox',
              limit: 10,
              live: 10 - available,
              available,
              counts_by_status: { active: 10 - available },
              observed_at: localTime,
            },
          });
        });
        await page.goto('/');
        await expect.poll(() => reads).toBe(1);
        await expect(page.getByRole('button', { name: 'New agent', exact: true })).toBeVisible();
        await page.evaluate(() => document.fonts.ready);
        // Keep capacity pending beyond the first visible frame to expose a late panel insertion.
        await page.waitForTimeout(700);
        const task = page.getByRole('textbox', { name: 'Your task' });
        const loading = page.getByRole('status').filter({ hasText: 'Loading Home' });
        await expect(loading).toHaveCount(1);
        await expect(loading).toBeVisible();
        await expect(loading).toHaveCSS('opacity', '1');
        await expect(loading.locator('.skeleton')).toBeVisible();
        if (width === 390) {
          const masthead = page.locator('.frame__topbar');
          await expect(masthead).toHaveCSS('height', '80px');
          await expect(masthead.getByText('Home', { exact: true })).toBeVisible();
          const entry = await masthead.getByRole('button', { name: 'New agent' }).boundingBox();
          expect(entry!.x).toBeGreaterThanOrEqual(210);
        }
        await expect.soft(task).toHaveCount(0, { timeout: 300 });
        if (outcome === 'ample') await page.screenshot({ path: info.outputPath('loading.png') });
        release();
        await expect(loading).toHaveCount(0);
        await expect(task).toHaveValue(capacityDraft);
        const panel = page.getByRole('region', { name: 'Sandbox capacity' });
        const start = page.getByRole('button', { name: 'Start task' });
        if (outcome === 'ample') await expect(panel).toHaveCount(0);
        if (outcome === 'near') await expect(panel.getByText('1 slot left')).toBeVisible();
        if (outcome === 'full')
          await expect(panel.getByText('Environment limit reached')).toBeVisible();
        if (outcome === 'error')
          await expect(panel.getByRole('alert')).toContainText('Capacity could not be checked');
        if (outcome === 'error' || outcome === 'full') await expect(start).toBeDisabled();
        else await expect(start).toBeEnabled();
        await expect(page.locator('.task-home__footer')).toHaveCSS(
          'height',
          width === 1440 ? '40px' : '44px',
        );
        const measurement = await page.evaluate(async () => {
          await new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          );
          return (
            window as unknown as { readCapacityMeasurement: () => CapacityMeasurement }
          ).readCapacityMeasurement();
        });
        await info.attach('capacity-measurement', {
          body: JSON.stringify({
            head: process.env.GITHUB_SHA,
            width,
            theme,
            outcome,
            reads,
            ...measurement,
          }),
          contentType: 'application/json',
        });
        expect(measurement.anchors.sort()).toEqual(Object.keys(capacityAnchors).sort());
        expect.soft(measurement.cls).toBeLessThanOrEqual(0.01);
        expect.soft(measurement.drift).toBeLessThanOrEqual(1);
        expect(reads).toBe(1);
        await page.screenshot({
          path: info.outputPath(outcome === 'ample' ? 'ready.png' : `${outcome}.png`),
        });
        if (outcome === 'error' || outcome === 'full') {
          await expect(panel.getByRole('button', { name: 'Environments' })).toBeEnabled();
          await panel
            .getByRole('button', {
              name: outcome === 'error' ? 'Check again' : 'Refresh Sandbox capacity',
            })
            .click();
          await expect(panel).toHaveCount(0);
          await expect(task).toHaveValue(capacityDraft);
          await expect(start).toBeEnabled();
          expect(reads).toBe(2);
        }
        expect(boundary.writes).toEqual([]);
        expect(boundary.errors).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      });
    }
  }
}

for (const width of [1440, 320]) {
  test(`LOCAL ${width}px Home preserves shared desktop choice and original recovery`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.route('**/api/v2/ui/task-experience', (route) =>
      route.fulfill({
        json: {
          object: 'cma.ui.task_experience',
          schema_version: 1,
          account_id: 'local-owner',
          capabilities: {
            task_home_admission: true,
            desktop_enable: true,
            suggested_followup_admission: false,
            browser_takeover: false,
            replay_presentation: false,
          },
        },
      }),
    );
    await page.route('**/openapi.json', (route) =>
      route.fulfill({
        json: {
          openapi: '3.1.0',
          info: { title: 'CMA', version: '1' },
          paths: {},
          components: {
            schemas: {
              AgentLifecycleCreateRequest: {
                properties: {
                  initial_message: { type: 'string' },
                  machine_included: { type: 'boolean' },
                },
              },
            },
          },
        },
      }),
    );
    const capabilityReads: string[] = [];
    page.on('request', (request) => {
      if (request.url().includes('/desktop-capability')) capabilityReads.push(request.url());
    });
    const writes: { body: unknown; key?: string }[] = [];
    await page.route('**/api/agent-manager/v1/agents', async (route) => {
      const request = route.request();
      writes.push({ body: request.postDataJSON(), key: request.headers()['idempotency-key'] });
      await route.abort('failed');
    });
    await page.setViewportSize({ width, height: 1000 });
    await page.goto('/');
    await page.getByRole('button', { name: /^Cloud computer/ }).click();
    const machine = page.getByRole('menuitemcheckbox', { name: 'Shared desktop' });
    const browser = page.getByRole('menuitemcheckbox', { name: 'Agent browser' });
    await expect(machine).toBeEnabled();
    await expect(browser).toHaveCount(0);
    await expect(machine).not.toBeChecked();

    await expect(page.getByRole('dialog')).toHaveCount(0);
    const task = '  Keep the original task\nand shared desktop choice  ';
    await machine.click();

    expect(writes).toHaveLength(0);
    for (const checkbox of [machine]) {
      const bounds = await checkbox.boundingBox();
      expect(bounds!.height).toBeGreaterThanOrEqual(44);
      expect(bounds!.x).toBeGreaterThanOrEqual(0);
      expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width);
    }
    await page.screenshot({ path: info.outputPath('home-desktop-options.png'), fullPage: true });
    await page.keyboard.press('Escape');
    await page.getByLabel('Your task').fill(task);
    await page.reload();
    await page.getByRole('button', { name: /^Cloud computer/ }).click();
    await expect(machine).toBeChecked();
    await expect(browser).toHaveCount(0);
    await expect(page.getByLabel('Your task')).toHaveValue(task);
    await expect(browser).toHaveCount(0);
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: 'Start task', exact: true }).click();
    const recover = page.getByRole('button', { name: 'Recover original task' });
    await expect(recover).toBeEnabled();
    await page.reload();
    await page.getByText('Setup details', { exact: true }).click();
    const environment = page.getByLabel('Requested environment');
    await expect(environment.getByText('Shared desktop', { exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: /^Cloud computer/ })).toHaveCount(0);
    await expect(machine).toHaveCount(0);
    await expect(browser).toHaveCount(0);
    expect(writes).toHaveLength(1);
    await recover.click();
    await expect.poll(() => writes.length).toBe(2);
    expect(writes[1]).toEqual(writes[0]);
    expect(writes[0]).toEqual({
      body: {
        name: 'New task',
        initial_message: task,
        machine_included: true,
      },
      key: expect.any(String),
    });
    await page.screenshot({ path: info.outputPath('home-recovery-frozen.png'), fullPage: true });
    expect(boundary.writes).toEqual([]);
    expect(capabilityReads).toEqual([]);
  });
}

for (const width of [1440, 390]) {
  test(`LOCAL ${width}px pending checks and refocus do not flash or move the composer`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    const policyReads: ((admitted: boolean) => Promise<void>)[] = [];
    await page.route('**/api/v2/ui/task-experience', (route) => {
      policyReads.push((admitted) =>
        route.fulfill({
          json: {
            object: 'cma.ui.task_experience',
            schema_version: 1,
            account_id: 'local-owner',
            capabilities: {
              task_home_admission: admitted,
              desktop_enable: false,
              suggested_followup_admission: false,
              browser_takeover: false,
              replay_presentation: false,
            },
          },
        }),
      );
    });
    let releaseSupport!: () => void;
    const supportBarrier = new Promise<void>((resolve) => {
      releaseSupport = resolve;
    });
    let supportRequested = false;
    await page.route('**/openapi.json', async (route) => {
      supportRequested = true;
      await supportBarrier;
      await route.fallback();
    });
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/');
    const home = page.locator('[data-task-home]');
    const fallback = home.getByText('Task creation is unavailable.', { exact: false });
    const entry = page.getByRole('button', { name: 'New agent', exact: true });
    await expect(page.getByText('Loading Home', { exact: true })).toBeVisible();
    await expect(home.getByLabel('Your task')).toHaveCount(0);
    await page.evaluate(() => document.fonts.ready);
    await expect
      .poll(() =>
        page.locator('.frame__center').evaluate((node) => node.getBoundingClientRect().right),
      )
      .toBe(width);
    await expect.poll(() => policyReads.length).toBeGreaterThan(0);
    await expect.poll(() => supportRequested).toBe(true);
    releaseSupport();
    await home.getByLabel('Your task').fill('A stable landing');
    await expect(fallback).toHaveCount(0);
    await expect(entry).toHaveCount(1);
    await expect(home.getByRole('button', { name: 'Start task' })).toBeDisabled();
    await expect(entry).toHaveAttribute('aria-busy', 'true');
    await expect(entry).toHaveAccessibleDescription('Checking access.');
    await entry.focus();
    await entry.press('Enter');
    await expect(home.getByRole('button', { name: 'Create agent' })).toHaveCount(0);
    const composer = home.locator('.task-home__composer');
    const before = await composer.boundingBox();
    const entryBefore = await entry.boundingBox();
    await Promise.all(policyReads.map((resolve) => resolve(true)));
    await expect(home.getByRole('button', { name: 'Start task' })).toBeEnabled();
    await expect(fallback).toHaveCount(0);
    await expect(entry).toHaveCount(1);
    expect(await composer.boundingBox()).toEqual(before);
    expect(await entry.boundingBox()).toEqual(entryBefore);
    await expect(entry).toBeEnabled();
    for (const admitted of [true, false]) {
      const count = policyReads.length;
      await emulateHidden(page, true);
      await emulateHidden(page, false);
      await expect.poll(() => policyReads.length).toBeGreaterThan(count);
      await expect(fallback).toHaveCount(0);
      await expect(entry).toHaveCount(1);
      await expect(home.getByRole('button', { name: 'Start task' })).toBeDisabled();
      expect(await composer.boundingBox()).toEqual(before);
      const respond = policyReads.at(-1);
      if (!respond) throw new Error('The foreground policy read was not recorded.');
      await respond(admitted);
      if (admitted) await expect(home.getByRole('button', { name: 'Start task' })).toBeEnabled();
    }
    await expect(fallback).toHaveCount(0);
    await expect(entry).toHaveCount(1);
    expect(await entry.boundingBox()).toEqual(entryBefore);
    await expect(entry).toBeEnabled();
    await expect(home.getByRole('button', { name: 'Start task' })).toBeDisabled();
    await entry.press('Enter');
    await expect(page.getByRole('button', { name: 'Create agent', exact: true })).toBeVisible();
    expect(boundary.writes).toEqual([]);
  });
}

for (const variant of previewCases) {
  const { width, theme, outcome } = variant;
  test(`LOCAL held Home reply ${width} ${theme} ${outcome}`, ({ page, baseURL }, info) =>
    checkHeldHomeReply(page, baseURL!, info, variant));
}
