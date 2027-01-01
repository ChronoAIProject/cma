import { expect, test } from '@playwright/test';
import { emulateHidden } from './fe-auth-reads.fixture';
import { LocalStartup, localTime } from './agent-startup-fixtures';

test('LOCAL Agents inventory withdraws prior rows when the same account loses a capability', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  if (!baseURL) throw new Error('A fixture origin is required');
  await boundary.route(page, baseURL);
  let reduced = false;
  let oldReadStarted: (() => void) | undefined;
  let newReadStarted: (() => void) | undefined;
  let releaseOld: (() => void) | undefined;
  let releaseNew: (() => void) | undefined;
  const oldStarted = new Promise<void>((resolve) => {
    oldReadStarted = resolve;
  });
  const newStarted = new Promise<void>((resolve) => {
    newReadStarted = resolve;
  });
  const oldPending = new Promise<void>((resolve) => {
    releaseOld = resolve;
  });
  const newPending = new Promise<void>((resolve) => {
    releaseNew = resolve;
  });
  let holdOld = false;
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: 'fixture-viewer',
        display_name: 'Fixture viewer',
        capabilities: reduced
          ? ['use_own_sandboxes']
          : ['use_own_sandboxes', 'manage_own_profiles'],
      },
    }),
  );
  const inventoryRoute = '**/api/v1/agents/provenance?*';
  await page.route(inventoryRoute, async (route) => {
    const current = reduced;
    if (current) {
      newReadStarted?.();
      await newPending;
    } else if (holdOld) {
      oldReadStarted?.();
      await oldPending;
    }
    await route.fulfill({
      json: {
        items: [
          {
            agent_id: boundary.agent.id,
            title: current ? 'Current resource' : 'Retiring resource',
            status: 'ready',
            creation_origin: 'manual',
            created_at: localTime,
            updated_at: localTime,
          },
        ],
      },
    });
  });

  try {
    const inventory = page.getByRole('region', { name: 'Personal tasks', exact: true });
    const refresh = inventory.getByRole('button', { name: 'Refresh', exact: true });
    const retiring = inventory.getByRole('link', { name: 'Retiring resource' });
    await test.step('Read the initial Agent inventory', async () => {
      // The lazy inventory route loads after navigation. Wait for its first read
      // before testing the rendered row.
      const initial = page.waitForResponse(
        (response) =>
          new URL(response.url()).pathname === '/api/v1/agents/provenance' && response.ok(),
      );
      await Promise.all([initial, page.goto('/agents')]);
      await refresh.waitFor({ state: 'visible' });
      await expect(retiring).toBeVisible();
    });
    await test.step('Hold a refresh from the original session', async () => {
      holdOld = true;
      await refresh.click();
      await oldStarted;
    });
    await test.step('Withdraw the old row while the new inventory is pending', async () => {
      await emulateHidden(page, true);
      reduced = true;
      await emulateHidden(page, false);
      await newStarted;
      await expect(retiring).toHaveCount(0);
    });
    await test.step('Show the new inventory without restoring the old row', async () => {
      releaseOld?.();
      releaseNew?.();
      await expect(inventory.getByRole('link', { name: 'Current resource' })).toBeVisible();
      await expect(retiring).toHaveCount(0);
    });
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  } finally {
    releaseOld?.();
    releaseNew?.();
  }
});
