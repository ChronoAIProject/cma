import { expect, test, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { noEffects } from './resource-lifecycle.fixture';

export async function expectUnavailableRuntime(page: Page, sandboxId: string) {
  await waitForDetailFailure(page, sandboxId, 503);
  const main = page.locator('.sandbox-page');
  const runtime = main.getByRole('region', { name: 'Runtime', exact: true });
  await expect(runtime.getByRole('status')).toHaveText('Runtime status unavailable');
  await expect(main.getByRole('button', { name: 'Pause', exact: true })).toBeDisabled();
  await expect(runtime.getByText('Fixture status unavailable')).toHaveCount(0);
}

async function waitForDetailFailure(page: Page, sandboxId: string, status: number) {
  const proof = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === `/api/v1/resource-access/sandbox/${sandboxId}` &&
      response.request().method() === 'GET' &&
      response.ok(),
  );
  await page.clock.runFor(30_001);
  await (await proof).finished();
  const failure = page.waitForResponse(
    (response) =>
      new URL(response.url()).pathname === `/api/v1/sandboxes/${sandboxId}` &&
      response.request().method() === 'GET' &&
      response.status() === status,
  );
  await page.clock.runFor(30_000);
  await failure;
}

export function checkRuntimeAccessWithdrawal() {
  for (const reason of [401, 403, 404, 'lease expiry'] as const)
    test(`LOCAL Sandbox Runtime withdraws on ${reason}`, async ({ page, baseURL }) => {
      await page.clock.install({ time: new Date('2026-11-23T00:00:00Z') });
      await page.clock.pauseAt(new Date('2026-11-23T00:00:01Z'));
      const boundary = new LocalStartup();
      boundary.sandbox = {
        ...boundary.sandbox,
        runtime_update: {
          current_version: 'registry.example/runtime:fixture',
          latest_version: 'registry.example/runtime:fixture',
          state: 'up_to_date',
          update_available: false,
          can_update: false,
          preserves_home: true,
        },
      };
      await boundary.route(page, baseURL!);
      const id = boundary.sandbox.id;
      await page.route(`**/api/v1/resource-access/sandbox/${id}`, (route) =>
        route.fulfill({
          json: {
            capabilities: ['view_details'],
            owner: { kind: 'person', is_current_person: true },
            revalidate_at: '2026-11-23T00:01:20Z',
            policy_revision: 1,
          },
        }),
      );
      let status = 200;
      await page.route(`**/api/v1/sandboxes/${id}`, (route) =>
        route.fulfill({
          status,
          json: status === 200 ? boundary.sandbox : { detail: 'Fixture status unavailable' },
        }),
      );
      await page.goto(`/sandboxes/${id}`);
      await page.getByRole('tab', { name: 'Machine', exact: true }).click();
      const runtime = page.getByRole('region', { name: 'Runtime', exact: true });
      await expect(runtime).toBeVisible();
      if (reason === 'lease expiry') {
        status = 503;
        await expectUnavailableRuntime(page, id);
        await page.clock.runFor(19_999);
      } else {
        status = reason;
        await waitForDetailFailure(page, id, status);
      }
      await expect(runtime).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Pause', exact: true })).toHaveCount(0);
    });
}

export function checkRuntimeAccessRecovery() {
  for (const width of [1440, 390]) {
    for (const recovery of ['manual', 'online'] as const) {
      test(`LOCAL Environment access recovers from 503 by ${recovery} at ${width}px`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: 900 });
        const boundary = new LocalStartup();
        boundary.sandbox.status = 'retired';
        await boundary.route(page, baseURL!);
        let unavailable = true;
        const observations: string[] = [];
        await page.route(
          /\/api\/v1\/(organizations|sandboxes|resource-access\/sandbox\/sbx_route)$/,
          (route) => {
            const path = new URL(route.request().url()).pathname;
            expect(route.request().method()).toBe('GET');
            observations.push(path);
            return unavailable
              ? route.fulfill({
                  status: 503,
                  json: { status: 503, detail: 'Fixture status unavailable' },
                })
              : route.fallback();
          },
        );
        await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}`, (route) => {
          expect(route.request().method()).toBe('GET');
          observations.push(new URL(route.request().url()).pathname);
          return route.fallback();
        });
        await page.goto(`/sandboxes/${boundary.sandbox.id}`);
        const heading = page.getByRole('heading', { name: 'Sandbox unavailable', exact: true });
        await expect(heading).toBeVisible();
        const result = await page.evaluate(
          async (id) => (await fetch(`/api/v1/sandboxes/${id}`)).json(),
          boundary.sandbox.id,
        );
        expect(result.status).toBe('retired');
        await expect(heading).toBeVisible();
        await expect(
          page.getByRole('button', { name: 'Retry environment check', exact: true }),
        ).toBeVisible();
        for (const theme of ['light', 'dark']) {
          await page.evaluate(
            (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
            theme === 'dark',
          );
          await page.screenshot({
            path: info.outputPath(`access-503-${recovery}-${width}-${theme}.png`),
            fullPage: true,
          });
        }
        unavailable = false;
        const before = observations.length;
        if (recovery === 'manual')
          await page.getByRole('button', { name: 'Retry environment check', exact: true }).click();
        else await page.evaluate(() => window.dispatchEvent(new Event('online')));
        await expect(
          page
            .locator('.sandbox-page')
            .getByRole('heading', { name: boundary.sandbox.name, exact: true }),
        ).toBeVisible();
        await expect(
          page.locator('.sandbox-page header').getByText('Deleted', { exact: true }),
        ).toBeVisible();
        await expect(heading).toHaveCount(0);
        const reads = observations.slice(before);
        const access = `/api/v1/resource-access/sandbox/${boundary.sandbox.id}`;
        const detail = `/api/v1/sandboxes/${boundary.sandbox.id}`;
        expect(reads.filter((path) => path === access).length).toBeGreaterThanOrEqual(2);
        expect(reads.indexOf(detail)).toBeGreaterThan(reads.indexOf(access));
        expect(reads.lastIndexOf(access)).toBeGreaterThan(reads.indexOf(detail));
        for (const theme of ['light', 'dark']) {
          await page.evaluate(
            (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
            theme === 'dark',
          );
          await page.screenshot({
            path: info.outputPath(`access-recovered-${recovery}-${width}-${theme}.png`),
            fullPage: true,
          });
        }
        noEffects(boundary);
      });
    }
  }
}
