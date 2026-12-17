import { test, expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { insideViewport, noEffects } from './resource-lifecycle.fixture';
import {
  checkRuntimeAccessRecovery,
  checkRuntimeAccessWithdrawal,
  expectUnavailableRuntime,
} from './runtime-overview-access.fixture';

for (const width of [1440, 390]) {
  test(`LOCAL Environment detail tabs at ${width}px`, async ({ page, baseURL }, info) => {
    await page.setViewportSize({ width, height: 900 });
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/agents/agt_contract/skills', (route) => {
      expect(route.request().method()).toBe('GET');
      return route.fulfill({
        json: {
          items: [
            {
              id: 'skill-fixture',
              name: 'TypeScript',
              source: 'ornn',
              version: '1.2',
              status: 'installed',
            },
          ],
          pending: false,
          can_install: true,
        },
      });
    });
    await page.route('**/api/v1/profile-authoring/skills*', (route) => {
      expect(route.request().method()).toBe('GET');
      return route.fulfill({
        json: { items: [{ id: 'skill-fixture', name: 'TypeScript', versions: ['1.2'] }] },
      });
    });
    await page.goto(`/sandboxes/${boundary.sandbox.id}`);
    const main = page.getByRole('main');
    await expect(main.getByRole('tab', { name: 'Overview', exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(
      main.getByRole('region', { name: 'Tasks' }).locator(`a[href="/agents/${boundary.agent.id}"]`),
    ).toBeVisible();
    await expect(main.getByRole('link', { name: 'GitHub', exact: true })).toHaveAttribute(
      'href',
      'https://catalog.example.test/services/catalog-github',
    );
    await main.getByRole('tab', { name: 'Machine', exact: true }).click();
    const machine = main.getByRole('tabpanel', { name: 'Machine', exact: true });
    const details = machine.getByText('Machine details', { exact: true });
    await details.click();
    await expect(main.getByText('Model access', { exact: true })).toBeVisible();
    await expect(main.getByText('Chrono LLM (public)', { exact: true })).toBeVisible();
    const workspaces = machine.getByRole('region', { name: 'Workspace list' });
    await expect(
      workspaces.getByRole('link', { name: boundary.workspace.path, exact: true }),
    ).toHaveAttribute('href', `/workspaces/${boundary.workspace.id}`);
    await expect(machine.getByText('Owner', { exact: true })).toBeVisible();
    await workspaces
      .getByRole('button', { name: 'New agent in project', exact: true })
      .click({ trial: true });
    await main.getByRole('tab', { name: 'Tools & Skills', exact: true }).click();
    const tools = main.getByRole('list', { name: 'Connected tools' });
    await expect(tools.getByText('GitHub', { exact: true })).toBeVisible();
    await expect(tools.getByText('Access granted', { exact: true })).toBeVisible();
    await expect(tools.getByRole('button', { name: 'View GitHub connections' })).toBeEnabled();
    await expect(
      main
        .getByRole('list', { name: 'Agent skill status' })
        .getByText('TypeScript', { exact: true }),
    ).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
      true,
    );
    await page.screenshot({
      path: info.outputPath(`sandbox-sections-${width}.png`),
      fullPage: true,
    });
    const more = page.getByRole('button', { name: 'More actions', exact: true });
    await more.click();
    await page.getByRole('menuitem', { name: 'Machine details', exact: true }).click();
    await expect(machine).toBeVisible();
    await expect(machine.getByText('Workspace limit', { exact: true })).toBeVisible();
    await insideViewport(main);
    for (const dark of [false, true]) {
      await page.evaluate(
        (value) => document.body.toggleAttribute('data-ds-dark-theme', value),
        dark,
      );
      await page.screenshot({
        path: info.outputPath(`technical-${width}-${dark}.png`),
        fullPage: true,
      });
    }
    await page.goto(`/agents/${boundary.agent.id}`);
    await page.getByRole('button', { name: 'More Agent actions' }).click();
    await page.getByRole('menuitem', { name: /^Update skills/ }).click();
    const skills = page.getByRole('dialog', { name: 'Choose skills' });
    const installed = skills.getByRole('list', { name: 'Agent skill status', exact: true });
    await expect(installed.getByText('TypeScript', { exact: true })).toBeVisible();
    await expect(installed).toContainText('1.2 · Installed');
    await skills.getByRole('button', { name: 'Close', exact: true }).click();
    noEffects(boundary);
  });
}

const runtimeVersion = `registry.example/runtime@sha256:${'a'.repeat(64)}`;
const nextRuntime = `registry.example/runtime@sha256:${'b'.repeat(64)}`;

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Shared desktop runtime warning clears and can recur at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      const boundary = new LocalStartup();
      const warning = 'The current Desktop runtime could not be confirmed';
      const release = 'v1.2.3';
      const confirmed = {
        image_origin: 'managed_machine',
        current_version: release,
        current_version_confirmed: true,
        latest_version: release,
        state: 'up_to_date',
        update_available: false,
        can_update: false,
        preserves_home: true,
      } as const;
      const unknown = {
        ...confirmed,
        current_version: null,
        current_version_confirmed: false,
        blocked_reason: `${warning}.`,
      };
      boundary.sandbox = { ...boundary.sandbox, status: 'reviving', runtime_update: unknown };
      await boundary.route(page, baseURL!);
      const path = `/sandboxes/${boundary.sandbox.id}`;
      await page.goto(path);
      const main = page.getByRole('main');
      await main.getByRole('tab', { name: 'Machine', exact: true }).click();
      const runtime = main
        .getByRole('tabpanel', { name: 'Machine', exact: true })
        .getByRole('region', { name: 'Runtime', exact: true });
      const summary = runtime.locator('summary');
      const notice = runtime.getByText(warning);
      const preserved = runtime.getByText(
        /Your existing home disk, files and conversations are preserved/,
      );
      const observe = async (status: 'active' | 'reviving', isConfirmed = false) => {
        boundary.sandbox = {
          ...boundary.sandbox,
          status,
          revision: boundary.sandbox.revision + 1,
          runtime_update: isConfirmed ? confirmed : unknown,
        };
        const read = boundary.waitForReadBody(page, new URL(`/api/v1${path}`, baseURL));
        for (const hidden of [true, false])
          await page.evaluate((hidden) => {
            Object.defineProperties(document, {
              hidden: { configurable: true, value: hidden },
              visibilityState: { configurable: true, value: hidden ? 'hidden' : 'visible' },
            });
            document.dispatchEvent(new Event('visibilitychange', { bubbles: true }));
          }, hidden);
        expect(await read).toMatchObject({ revision: boundary.sandbox.revision });
      };

      await expect(main.locator('header').getByText('Resuming')).toBeVisible();
      await expect(runtime.getByRole('status')).toHaveText('Runtime version unconfirmed');
      await expect(notice).toHaveCount(1);
      await expect(preserved).toBeVisible();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await summary.press('Enter');
      expect((await runtime.ariaSnapshot()).split(warning)).toHaveLength(2);
      await expect(summary).toBeFocused();
      await runtime.screenshot({ path: info.outputPath('runtime-unconfirmed.png') });

      await observe('reviving');
      await expect(notice).toHaveCount(1);
      await expect(summary).toBeFocused();

      await observe('active', true);
      await expect(runtime.getByRole('status')).toHaveText('Runtime up to date');
      await expect(notice).toHaveCount(0);
      await expect(runtime.getByText('Current runtime').locator('..')).toContainText(release);
      await expect(runtime.getByText(/automatic updates/i)).toHaveCount(0);
      expect(await runtime.ariaSnapshot()).not.toContain(warning);
      await expect(preserved).toBeVisible();
      await expect(summary).toBeFocused();
      await runtime.screenshot({ path: info.outputPath('runtime-confirmed.png') });

      await observe('active');
      await expect(runtime.getByRole('status')).toHaveText('Runtime version unconfirmed');
      await expect(notice).toHaveCount(1);
      expect((await runtime.ariaSnapshot()).split(warning)).toHaveLength(2);
      await expect(preserved).toBeVisible();
      await expect(summary).toBeFocused();
      noEffects(boundary);
    });
  }
}

const lifecycleCases = [
  ['latest', 'Runtime up to date', 'done'],
  ['unknown', 'Runtime version unconfirmed', 'neutral'],
  ['mismatch', 'Runtime version unconfirmed', 'neutral'],
  ['retiring', 'Environment retiring', 'neutral'],
  ['retired', 'Environment retired', 'neutral'],
  ['read-failure', 'Runtime status unavailable', 'warning'],
  ['unconfirmed', 'Runtime update unconfirmed', 'warning'],
] as const;

for (const width of [1440, 390]) {
  for (const [state, title, tone] of lifecycleCases) {
    test(`LOCAL environment lifecycle ${state} at ${width}px`, async ({ page, baseURL }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      if (state === 'read-failure' || state === 'unconfirmed') {
        await page.clock.install({ time: new Date('2026-11-23T00:00:00Z') });
        await page.clock.pauseAt(new Date('2026-11-23T00:00:01Z'));
      }
      await page.addInitScript(() => {
        Object.defineProperty(navigator, 'clipboard', {
          value: { writeText: () => Promise.reject(new Error('Clipboard denied')) },
          configurable: true,
        });
      });
      const boundary = new LocalStartup();
      boundary.sandbox = {
        ...boundary.sandbox,
        status: state === 'retired' || state === 'retiring' ? state : 'active',
        runtime_version: runtimeVersion,
        runtime_update: {
          current_version: state === 'unknown' ? null : runtimeVersion,
          latest_version:
            state === 'mismatch' || state === 'unconfirmed' ? nextRuntime : runtimeVersion,
          state: state === 'unconfirmed' ? 'available' : 'up_to_date',
          update_available: state === 'unconfirmed',
          can_update: state === 'unconfirmed',
          preserves_home: true,
        },
      };
      await boundary.route(page, baseURL!);
      let failedRead = false;
      await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}`, (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill(
          failedRead
            ? {
                status: 503,
                json: { code: 'unavailable', detail: 'Fixture status unavailable', status: 503 },
              }
            : { json: boundary.sandbox },
        );
      });
      const commands: { body: unknown; key: string | undefined }[] = [];
      await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}/runtime-update`, (route) => {
        expect(route.request().method()).toBe('POST');
        commands.push({
          body: route.request().postDataJSON(),
          key: route.request().headers()['idempotency-key'],
        });
        return route.abort('connectionfailed');
      });
      await page.goto(`/sandboxes/${boundary.sandbox.id}`);
      const main = page.getByRole('main');
      await main.getByRole('tab', { name: 'Machine', exact: true }).click();
      const runtime = main
        .getByRole('tabpanel', { name: 'Machine', exact: true })
        .getByRole('region', { name: 'Runtime', exact: true });
      await expect(runtime).toBeVisible();
      if (state === 'read-failure') {
        await expect(runtime.getByRole('status')).toHaveText('Runtime up to date');
        failedRead = true;
        await expectUnavailableRuntime(page, boundary.sandbox.id);
      }
      if (state === 'unconfirmed') {
        await runtime.getByRole('button', { name: 'Update runtime', exact: true }).click();
        await expect(runtime.getByRole('alert')).toContainText(
          'We couldn’t confirm the update. Check its status again.',
        );
        const nextDetail = page.waitForResponse(
          (response) =>
            new URL(response.url()).pathname.endsWith(`/sandboxes/${boundary.sandbox.id}`) &&
            response.request().method() === 'GET' &&
            response.ok(),
        );
        boundary.sandbox.runtime_update = {
          ...boundary.sandbox.runtime_update!,
          latest_version: 'registry.example/runtime:newer',
        };
        await page.clock.runFor(2001);
        await nextDetail;
        await expect(
          runtime.getByText('registry.example/runtime:newer', { exact: true }),
        ).toHaveCount(1);
      }
      await expect(runtime.getByRole('status')).toHaveText(title);
      await expect(runtime.locator('.statedot')).toHaveAttribute('data-state', tone);
      if (state !== 'latest') {
        await expect(runtime.getByText('Runtime up to date', { exact: true })).toHaveCount(0);
        await expect(runtime.getByText('Runtime updated', { exact: true })).toHaveCount(0);
      }
      if (state === 'retired' || state === 'retiring') {
        await expect(
          runtime.getByText('Your existing home disk, files and conversations are preserved.', {
            exact: true,
          }),
        ).toHaveCount(0);
        await expect(
          main.getByText('Resources are available when this Sandbox has an Agent.', {
            exact: true,
          }),
        ).toHaveCount(0);
      }
      if (state === 'retired') await expect(runtime).toContainText('no longer running');
      const summary = runtime.locator('summary');
      const currentRuntime = runtime.getByText('Current runtime', { exact: true });
      await expect(currentRuntime).toBeHidden();
      for (const theme of ['light', 'dark']) {
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await main.evaluate((element) => element.scrollTo({ top: 0 }));
        await page.screenshot({
          path: info.outputPath(`${state}-${width}-${theme}.png`),
          fullPage: true,
        });
        await summary.focus();
        await page.keyboard.press('Shift+Tab');
        await page.keyboard.press('Tab');
        await expect(summary).toBeFocused();
        expect(await summary.evaluate((element) => element.matches(':focus-visible'))).toBe(true);
        expect(await summary.evaluate((element) => getComputedStyle(element).boxShadow)).not.toBe(
          'none',
        );
        expect((await summary.boundingBox())!.height).toBeGreaterThanOrEqual(44);
        await page.keyboard.press('Enter');
        await expect(currentRuntime).toBeVisible();
        await expect(runtime.getByText(boundary.sandbox.id, { exact: true })).toHaveCount(0);
        const copy = runtime.getByRole('button', { name: 'Copy technical details', exact: true });
        expect((await copy.boundingBox())!.height).toBeGreaterThanOrEqual(width === 1440 ? 36 : 44);
        await copy.click();
        const fallback = runtime.getByRole('textbox', { name: 'Technical details to copy' });
        await expect(fallback).toBeFocused();
        await expect(fallback).toHaveAttribute('readonly', '');
        expect(
          await fallback.evaluate(
            (element: HTMLTextAreaElement) => element.selectionEnd - element.selectionStart,
          ),
        ).toBe((await fallback.inputValue()).length);
        const copied = await fallback.inputValue();
        expect(copied).toContain('Current runtime:');
        expect(copied).toContain('Latest runtime:');
        expect(copied).not.toContain(boundary.sandbox.id);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`${state}-details-${width}-${theme}.png`),
          fullPage: true,
        });
        await summary.focus();
        await page.keyboard.press('Enter');
        await expect(currentRuntime).toBeHidden();
      }
      if (state === 'unconfirmed') {
        expect(commands).toHaveLength(1);
        expect(commands[0]!.body).toEqual({ target_version: nextRuntime });
        expect(commands[0]!.key).toBeTruthy();
        await runtime.getByRole('button', { name: 'Retry update request', exact: true }).click();
        await expect(runtime.getByRole('alert')).toContainText(
          'We couldn’t confirm the update. Check its status again.',
        );
        expect(commands).toHaveLength(2);
        expect(commands[1]).toEqual(commands[0]);
      } else expect(commands).toEqual([]);
      noEffects(boundary);
    });
  }
}

for (const viewport of [
  { width: 320, height: 900 },
  { width: 360, height: 900 },
  { width: 720, height: 450 },
]) {
  test(`LOCAL environment details reflow at ${viewport.width}x${viewport.height}`, async ({
    page,
    baseURL,
  }, info) => {
    await page.setViewportSize(viewport);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const boundary = new LocalStartup();
    boundary.sandbox.runtime_update = {
      current_version: runtimeVersion,
      latest_version: runtimeVersion,
      state: 'up_to_date',
      update_available: false,
      can_update: false,
      preserves_home: true,
    };
    await boundary.route(page, baseURL!);
    await page.goto(`/sandboxes/${boundary.sandbox.id}`);
    await page.getByRole('tab', { name: 'Machine', exact: true }).click();
    const runtime = page.getByRole('region', { name: 'Runtime', exact: true });
    const summary = runtime.locator('summary');
    await summary.focus();
    await page.keyboard.press('Enter');
    for (const theme of ['light', 'dark']) {
      await page.evaluate(
        (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
        theme === 'dark',
      );
      await runtime.getByRole('button', { name: 'Copy technical details' }).click({ trial: true });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
        true,
      );
      expect(await runtime.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(
        true,
      );
      await page.screenshot({
        path: info.outputPath(`details-reflow-${viewport.width}-${theme}.png`),
        fullPage: true,
      });
    }
    // 720x450 is the layout viewport equivalent of 1440x900 at 200%, not native zoom.
    noEffects(boundary);
  });
}

checkRuntimeAccessRecovery();
checkRuntimeAccessWithdrawal();
