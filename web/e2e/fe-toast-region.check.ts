import { expect, test, type Locator, type Page } from '@playwright/test';
import { writeFileSync } from 'node:fs';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { environments, navigation } from './resource-lifecycle.fixture';

async function startCapture(page: Page) {
  return page.evaluate(() => {
    type Capture = {
      cls: number;
      frames: number;
      drift: number;
      flashes: number;
      settled: boolean;
      started: number;
      shifts: { value: number; elements: string[] }[];
    };
    const capture: Capture = {
      cls: 0,
      frames: 0,
      drift: 0,
      flashes: 0,
      settled: false,
      started: performance.now(),
      shifts: [],
    };
    const landmark = () =>
      [document.querySelector('main'), document.querySelector('main h1')].map((node) => {
        const rect = node?.getBoundingClientRect();
        if (!rect) throw new Error('Missing layout landmark');
        return [rect.x, rect.y, rect.width, rect.height];
      });
    const initial = landmark();
    const observer = new PerformanceObserver((list) => {
      for (const entry of list.getEntries() as (PerformanceEntry & {
        value: number;
        hadRecentInput: boolean;
        sources?: { node?: Element }[];
      })[]) {
        if (!entry.hadRecentInput) {
          capture.cls += entry.value;
          capture.shifts.push({
            value: entry.value,
            elements: (entry.sources ?? []).map(
              ({ node }) => node?.nodeName + ' ' + (node?.className ?? ''),
            ),
          });
        }
      }
    });
    observer.observe({ type: 'layout-shift', buffered: false });
    const mutation = new MutationObserver(() => {
      if (
        !capture.settled &&
        document
          .querySelector('[aria-label="Current notifications"]')
          ?.textContent?.includes('Sandbox paused.')
      )
        capture.flashes += 1;
    });
    mutation.observe(document.body, { childList: true, subtree: true, characterData: true });
    const sample = () => {
      const current = landmark();
      for (const [index, rect] of current.entries())
        for (const [axis, coordinate] of rect.entries())
          capture.drift = Math.max(capture.drift, Math.abs(coordinate - initial[index]![axis]!));
      capture.frames += 1;
      if (performance.now() - capture.started < 15000) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
    const bridge = window as unknown as { toastCapture: Capture };
    bridge.toastCapture = capture;
    return capture.started;
  });
}

async function finishCapture(page: Page, start: number) {
  const elapsed = await page.evaluate((started) => performance.now() - started, start);
  if (elapsed < 15000) await page.waitForTimeout(15000 - elapsed);
  return page.evaluate(
    () =>
      (
        window as unknown as {
          toastCapture: { cls: number; frames: number; drift: number; flashes: number };
        }
      ).toastCapture,
  );
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`ToastRegion ${width} ${theme}: lifecycle and background cleanup`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const height = width === 390 ? 844 : 900;
      const otherId = 'sbx_cleanup_fixture';
      let cleanupComplete = false;
      let pauseCalls = 0;
      const pausedId = 'sbx_pause_fixture';
      const pausedName = 'Background environment';
      let target: typeof boundary.sandbox = {
        ...boundary.sandbox,
        id: pausedId,
        name: pausedName,
        status: 'active',
        lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
        workspaces: [],
        workspace_count: 0,
        worktree_count: 0,
        agent_count: 0,
      };
      const path = `/api/v1/sandboxes/${pausedId}`;
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        ({ theme, otherId }) => {
          localStorage.setItem('cma:appearance', theme);
          localStorage.setItem(
            `cma:deletion-requests:local-owner:${otherId}`,
            JSON.stringify({
              key: otherId,
              accepted: true,
              action: { kind: 'delete_sandbox', sandboxId: otherId },
            }),
          );
        },
        { theme, otherId },
      );
      await boundary.route(page, baseURL!);
      await page.route(/\/api\/v1\/sandboxes(?:\?|$)/, (route) =>
        route.fulfill({ json: { items: [boundary.sandbox, target] } }),
      );
      await page.route(`**${path}`, (route) => route.fulfill({ json: target }));
      await page.route(`**${path}/pause`, (route) => {
        expect(route.request().method()).toBe('POST');
        pauseCalls += 1;
        target = {
          ...target,
          status: 'pausing',
          lifecycle: {
            pause: { allowed: false },
            revive: { allowed: false },
            operation: { op_id: 'fixture-pause', op_kind: 'pause_sandbox', phase: 'executing' },
            result: {
              state: 'in_progress',
              operation_id: 'fixture-pause',
              started_at: localTime,
              continuing: true,
              actions: ['observe'],
            },
          },
        };
        return route.fulfill({ status: 202, json: target });
      });
      await page.route(`**/api/v1/sandboxes/${otherId}`, (route) =>
        route.fulfill({
          json: {
            ...boundary.sandbox,
            id: otherId,
            name: 'Synthetic cleanup environment',
            status: cleanupComplete ? 'retired' : 'retiring',
            lifecycle: undefined,
            workspaces: [],
            workspace_count: 0,
            agent_count: 0,
            worktree_count: 0,
          },
        }),
      );
      await page.goto('/');
      const notifications = page.getByRole('list', { name: 'Current notifications' });
      await expect(page.getByRole('main').getByRole('heading', { level: 1 })).toBeVisible();
      await expect(notifications).toContainText('Deleting 1 environment');
      await environments(page);
      await page.getByRole('button', { name: 'Expand Idle · No tasks sandboxes' }).click();
      await page
        .getByRole('button', { name: `Options for ${pausedName}`, exact: true })
        .click({ timeout: 6000 });
      const pause = page.getByRole('menuitem', { name: 'Pause', exact: true });
      await expect(pause).toBeEnabled();
      await page.evaluate(() => document.fonts.ready);
      const start = await startCapture(page);
      await pause.click();
      if (width === 390) await navigation(page, false);
      await expect(notifications).toContainText('Pause request accepted.');
      await page.waitForTimeout(1000);
      await expect(notifications).not.toContainText('Sandbox paused.');
      await page.evaluate(() => {
        (window as unknown as { toastCapture: { settled: boolean } }).toastCapture.settled = true;
      });
      target = {
        ...target,
        status: 'paused',
        lifecycle: { pause: { allowed: false }, revive: { allowed: true } },
      };
      const success = notifications.getByText('Sandbox paused.', { exact: true });
      await expect(success).toBeVisible({ timeout: 15000 });
      await expect(page.getByRole('region', { name: 'Notifications' })).toHaveCount(1);
      await page.screenshot({ path: info.outputPath(`candidate-${width}-${theme}.png`) });
      await expect(success).not.toBeVisible({ timeout: 6500 });
      expect(pauseCalls).toBe(1);
      cleanupComplete = true;
      await expect(
        notifications.getByText('Deleting 1 environment', { exact: true }),
      ).not.toBeVisible({ timeout: 15000 });
      const metrics = await finishCapture(page, start);
      writeFileSync(info.outputPath('layout-evidence.json'), JSON.stringify(metrics, null, 2));
      await info.attach('layout-evidence', {
        body: JSON.stringify({ width, height, theme, ...metrics }, null, 2),
        contentType: 'application/json',
      });
      expect(metrics.cls).toBeLessThanOrEqual(0.01);
      expect(metrics.drift).toBeLessThanOrEqual(1);
      expect(metrics.flashes).toBe(0);
      expect(metrics.frames).toBeGreaterThan(100);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      ).toBe(true);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

const recoveryId = '02468ace13579bdf02468ace13579bdf';
const recoveryError = 'SYNTHETIC_RAW_ERROR: upstream deletion failed';
const recoveryProtocolName = 'Preference-Applied';
const safeRecoveryName = 'Research environment';

async function recoveryLeaks(surface: Locator): Promise<string[]> {
  return surface.evaluate(
    (root, forbidden) => {
      const leaks: string[] = [];
      const matches = (value: string) => forbidden.some((sentinel) => value.includes(sentinel));
      for (const element of [root, ...root.querySelectorAll('*')]) {
        for (const { name, value } of element.attributes) {
          if (/^(?:aria-|data-tooltip|title$|alt$|placeholder$)/.test(name) && matches(value))
            leaks.push(name);
        }
        const details = element.closest('details:not([open])');
        const isTechnicalReference =
          details?.firstElementChild?.textContent === 'Technical details' &&
          !element.closest('summary');
        if (isTechnicalReference) continue;
        if (
          [...element.childNodes].some(
            (node) => node.nodeType === Node.TEXT_NODE && matches(node.textContent ?? ''),
          )
        )
          leaks.push('text');
      }
      return leaks;
    },
    [recoveryId, recoveryError, recoveryProtocolName],
  );
}

async function measureControl(control: Locator, size: number, square = false) {
  await expect(control).toBeVisible();
  const box = (await control.boundingBox())!;
  expect(box.height).toBeGreaterThanOrEqual(size);
  if (square) {
    expect(box.width).toBe(box.height);
    expect(box.width).toBe(size);
  }
  return { width: box.width, height: box.height };
}

for (const width of [1440, 390]) {
  for (const { theme, fixture, name } of [
    { theme: 'light', fixture: 'safe name', name: safeRecoveryName },
    { theme: 'dark', fixture: 'raw error only', name: recoveryError },
    { theme: 'dark', fixture: 'protocol only', name: recoveryProtocolName },
  ] as const) {
    test(`Deletion recovery ${width} ${theme}: ${fixture} and control sizes`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const size = width === 390 ? 44 : 36;
      let failedRead = false;
      let backendRefusals = 0;
      const hasSafeName = name === safeRecoveryName;
      const expectedName = hasSafeName ? name : 'Environment';
      const sandbox = {
        ...boundary.sandbox,
        id: recoveryId,
        name,
        status: 'retiring',
        workspaces: [],
        workspace_count: 0,
        worktree_count: 0,
        agent_count: 0,
      };
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        ({ theme, id, error }) => {
          localStorage.setItem('cma:appearance', theme);
          localStorage.setItem(
            `cma:deletion-requests:local-owner:${id}`,
            JSON.stringify({
              key: id,
              accepted: true,
              action: { kind: 'delete_sandbox', sandboxId: id },
            }),
          );
          Object.defineProperty(navigator, 'clipboard', {
            configurable: true,
            value: {
              writeText: async () => {
                throw new Error(error);
              },
            },
          });
        },
        { theme, id: recoveryId, error: recoveryError },
      );
      await boundary.route(page, baseURL!);
      await page.route(/\/api\/v1\/sandboxes(?:\?|$)/, (route) =>
        route.fulfill({ json: { items: [boundary.sandbox, sandbox] } }),
      );
      await page.route(`**/api/v1/sandboxes/${recoveryId}`, (route) =>
        route.fulfill({ json: sandbox }),
      );
      await page.route(`**/api/v1/sandboxes/${recoveryId}/events**`, (route) => {
        if (!failedRead) return route.fulfill({ json: [] });
        backendRefusals += 1;
        return route.fulfill({ status: 503, json: { code: 'unavailable', detail: recoveryError } });
      });
      await page.goto('/');
      await expect(page.locator('.task-home__content')).toBeVisible();
      await expect(page.locator('.task-home__content')).not.toBeEmpty();
      await expect(page.getByRole('main').getByRole('heading', { level: 1 })).toBeVisible();
      await navigation(page, true);
      await expect(page.locator('.deletion-progress__name')).toHaveCount(1);
      const toasts = page.getByRole('region', { name: 'Notifications' });
      const action = toasts.getByRole('button', { name: 'View status', exact: true });
      const dismiss = toasts.getByRole('button', { name: 'Dismiss notification' });
      await page.evaluate(() => document.fonts.ready);
      const start = await startCapture(page);
      const geometry = {
        toastAction: await measureControl(action, size),
        toastDismiss: await measureControl(dismiss, size, true),
      };
      await dismiss.click();
      await expect(toasts.getByRole('list')).toBeHidden();
      await navigation(page, true);
      if (hasSafeName)
        await expect(
          page.locator('.deletion-progress__name').filter({ hasText: name }),
        ).toHaveCount(1);
      const recovery = page.getByRole('button', { name: 'View deletion receipts' });
      const entry = await measureControl(recovery, size);
      await recovery.click();
      const modal = page.getByRole('dialog', { name: 'Deletion progress' });
      const receipt = modal.getByRole('button', { name: 'View Sandbox deletion status (1)' });
      const receiptAction = await measureControl(receipt, size);
      expect(await recoveryLeaks(modal)).toEqual([]);
      await expect(
        modal.getByText(hasSafeName ? name : 'Sandbox 1', { exact: true }),
      ).toBeVisible();
      await page.screenshot({ path: info.outputPath('recovery-dialog.png') });
      failedRead = true;
      await receipt.click();
      const detail = page.getByRole('dialog', { name: 'Deleting Sandbox' });
      await expect(detail.getByText(/Deletion status could not be refreshed/)).toBeVisible();
      expect(backendRefusals).toBeGreaterThan(0);
      const technical = detail
        .locator('details')
        .filter({ has: page.getByText('Technical details', { exact: true }) });
      await expect(technical).toHaveJSProperty('open', false);
      expect(await recoveryLeaks(detail)).toEqual([]);
      await page.keyboard.press('Escape');
      await expect(detail).toHaveCount(0);
      if (width === 390) await navigation(page, true);
      await page.getByText('Cleaning up 1 sandbox', { exact: true }).click();
      const rows = page.getByRole('list', { name: 'Sandbox deletion progress' });
      expect(await recoveryLeaks(rows)).toEqual([]);
      const copy = rows.getByRole('button', { name: `Copy support reference for ${expectedName}` });
      const sidebarAction = await measureControl(
        rows.getByRole('button', { name: `View status for ${expectedName}` }),
        size,
      );
      const copyAction = await measureControl(copy, size, true);
      await page.screenshot({ path: info.outputPath('recovery-sidebar-expanded.png') });
      const toastSurface = page.locator('[aria-label="Notifications"]');
      const copyError = 'Copy unavailable. Try again or contact support.';
      await copy.click();
      await expect(toastSurface).toContainText(copyError);
      if (width === 390) await navigation(page, false);
      await dismiss.click();
      await expect(toastSurface).not.toContainText(copyError);
      if (width === 390) await navigation(page, true);
      await copy.click();
      await expect(toastSurface).toContainText(copyError);
      expect(await recoveryLeaks(rows)).toEqual([]);
      expect(await recoveryLeaks(toastSurface)).toEqual([]);
      if (width === 390) await navigation(page, true);
      await recovery.click();
      const metrics = await finishCapture(page, start);
      writeFileSync(info.outputPath('recovery-layout.json'), JSON.stringify(metrics, null, 2));
      expect(metrics.cls).toBeLessThanOrEqual(0.01);
      expect(metrics.drift).toBeLessThanOrEqual(1);
      expect(metrics.flashes).toBe(0);
      expect(metrics.frames).toBeGreaterThan(100);
      const mutations = [
        { name: 'modal text ID', surface: modal, attribute: '', value: recoveryId },
        {
          name: 'sidebar title ID',
          surface: page.locator('.deletion-progress__list').first(),
          attribute: 'title',
          value: recoveryId,
        },
        {
          name: 'modal aria raw error',
          surface: modal,
          attribute: 'aria-label',
          value: recoveryError,
        },
        {
          name: 'toast text raw error',
          surface: toastSurface,
          attribute: '',
          value: recoveryError,
        },
        {
          name: 'sidebar protocol title',
          surface: page.locator('.deletion-progress__list').first(),
          attribute: 'title',
          value: recoveryProtocolName,
        },
      ];
      for (const { surface, attribute, value } of mutations) {
        await surface.evaluate(
          (element, { attribute, value }) => {
            const probe = document.createElement('span');
            probe.dataset.leakProbe = 'true';
            if (attribute) probe.setAttribute(attribute, value);
            else probe.textContent = value;
            element.append(probe);
          },
          { attribute, value },
        );
        expect(await recoveryLeaks(surface)).toContain(attribute || 'text');
        await surface.locator('[data-leak-probe]').evaluate((probe) => probe.remove());
        expect(await recoveryLeaks(surface)).toEqual([]);
      }
      writeFileSync(
        info.outputPath('recovery-evidence.json'),
        JSON.stringify(
          {
            width,
            theme,
            fixture,
            ...geometry,
            entry,
            receiptAction,
            sidebarAction,
            copyAction,
            backendRefusals,
            metrics,
            detectedMutations: mutations.map(({ name }) => name),
          },
          null,
          2,
        ),
      );
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
