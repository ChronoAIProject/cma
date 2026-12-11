import { expect, test } from '@playwright/test';
import { writeFileSync } from 'node:fs';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { environments, navigation } from './resource-lifecycle.fixture';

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
      const start = await page.evaluate(() => {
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
              capture.drift = Math.max(
                capture.drift,
                Math.abs(coordinate - initial[index]![axis]!),
              );
          capture.frames += 1;
          if (performance.now() - capture.started < 15000) requestAnimationFrame(sample);
        };
        requestAnimationFrame(sample);
        const bridge = window as unknown as { toastCapture: Capture };
        bridge.toastCapture = capture;
        return capture.started;
      });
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
      const elapsed = await page.evaluate((started) => performance.now() - started, start);
      if (elapsed < 15000) await page.waitForTimeout(15000 - elapsed);
      const metrics = await page.evaluate(
        () =>
          (
            window as unknown as {
              toastCapture: { cls: number; frames: number; drift: number; flashes: number };
            }
          ).toastCapture,
      );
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
