import { expect, test } from '@playwright/test';
import type { AccountDeletionReceipt } from '../src/api-client';
import { LocalStartup, recorded } from './agent-startup-fixtures';

const fixture = 'account-deletion.json';
const running = recorded<AccountDeletionReceipt>(fixture, 'account-deletion-status');
const notFound = recorded<object>(fixture, 'account-deletion-status-before-request');
const ownerRequired = recorded<object>(fixture, 'account-deletion-get-nonhuman');
const completed: AccountDeletionReceipt = {
  ...running,
  status: 'completed',
  step: 'verify_no_residue',
  completed_at: '2026-11-15T12:00:00Z',
  steps: (
    [
      'inventory',
      'retire_sandboxes',
      'release_homes',
      'erase_records',
      'erase_objects',
      'revoke_credentials',
      'verify_no_residue',
    ] as const
  ).map((step) => ({
    step,
    completed_at: '2026-11-15T12:00:00Z',
    counts: {},
  })),
};

for (const { theme, width } of [
  { theme: 'light', width: 390 },
  { theme: 'dark', width: 390 },
  { theme: 'light', width: 1600 },
  { theme: 'dark', width: 1600 },
] as const) {
  test(`LOCAL account deletion receipt is read-only at ${width}px in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await page.addInitScript(
      (appearance) => localStorage.setItem('cma:appearance', appearance),
      theme,
    );
    await page.setViewportSize({ width, height: 900 });
    await boundary.route(page, baseURL!);
    let response = { status: 200, body: running as object };
    const failedMethods: string[] = [];
    let reads = 0;
    await page.route('**/api/v1/account/deletion', (route) => {
      const method = route.request().method();
      if (method !== 'GET') {
        failedMethods.push(method);
        return route.abort();
      }
      reads++;
      return route.fulfill({
        status: response.status,
        headers: { 'cache-control': 'private, no-store' },
        json: response.body,
      });
    });

    const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
    if (width === 390) {
      let releaseSession!: () => void;
      const sessionGate = new Promise<void>((resolve) => {
        releaseSession = resolve;
      });
      await page.route(
        '**/auth/session',
        async (route) => {
          await sessionGate;
          await route.fallback();
        },
        { times: 1 },
      );
      try {
        const session = page.waitForRequest('**/auth/session');
        await page.goto('/agent-manager');
        await session;
        await expect(navigation).toHaveCount(0);
        const openNavigation = navigation.press('Enter');
        releaseSession();
        await openNavigation;
      } finally {
        releaseSession();
      }
    } else {
      await page.goto('/agent-manager');
    }
    await page.getByRole('button', { name: /Account menu for/ }).press('Enter');
    await page.getByRole('menuitem', { name: 'Account deletion', exact: true }).press('Enter');
    await expect(page).toHaveURL(/\/account\/deletion$/);
    const heading = page.getByRole('heading', { name: 'Account deletion', exact: true });
    await expect(heading).toBeFocused();
    await expect(page.getByRole('heading', { name: 'What account deletion covers' })).toBeVisible();
    const status = page.getByRole('region', { name: 'Request status' });
    await expect(status.getByText('Cleanup in progress', { exact: true })).toBeVisible();
    const refresh = status.getByRole('button', { name: 'Refresh status' });

    response = { status: 200, body: completed };
    await refresh.press('Enter');
    await expect(status.getByText('Cleanup reported complete')).toBeVisible();
    await expect(page.getByRole('region', { name: 'Cleanup steps' }).getByText('Done')).toHaveCount(
      7,
    );
    await expect(refresh).toBeFocused();
    expect(
      await page.getByRole('main').evaluate((main) => main.scrollWidth <= main.clientWidth),
    ).toBe(true);
    expect(new URL(page.url()).search).toBe('');
    expect(await page.getByText(running.id, { exact: true }).count()).toBe(0);

    response = { status: 403, body: ownerRequired };
    await refresh.press('Enter');
    await expect(status.getByText(/verified account owner session/)).toBeVisible();
    await expect(status.getByText('Cleanup reported complete')).toHaveCount(0);
    response = { status: 404, body: notFound };
    await refresh.press('Enter');
    await expect(status.getByText(/no account deletion request on record/)).toBeVisible();
    await page.reload();
    await expect(status.getByText(/no account deletion request on record/)).toBeVisible();

    let releaseCapacity!: () => void;
    const capacityGate = new Promise<void>((resolve) => {
      releaseCapacity = resolve;
    });
    await page.route(
      '**/api/v1/sandboxes/capacity',
      async (route) => {
        await capacityGate;
        await route.fallback();
      },
      { times: 1 },
    );

    const main = page.getByRole('main');
    const loading = main.getByText('Loading Home', { exact: true });
    try {
      await page.keyboard.press('Tab');
      await expect(page.getByRole('button', { name: 'Back to CMA' })).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL(/\/agent-manager$/);
      await expect(main).toBeFocused();
      await expect(loading).toBeVisible();
      await page.keyboard.press('Tab');
      await expect(loading).toBeFocused();
    } finally {
      releaseCapacity();
    }
    await expect(loading).toBeHidden();
    await expect(main.locator(':focus')).toBeVisible();
    expect(reads).toBeGreaterThanOrEqual(5);
    expect(failedMethods).toEqual([]);
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
