import { expect, test } from '@playwright/test';
import type { Bot } from '../src/api-client/index';
import { LocalStartup, recorded } from './agent-startup-fixtures';

function gate() {
  let resolve!: () => void;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

for (const transition of ['account', 'capability'] as const) {
  test(`LOCAL consumer details discard cached data after the ${transition} changes`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    const original = recorded<Bot>('bots.json', 'bots-get-success');
    const first = { ...original, owner: 'fixture-first', name: 'First consumer' };
    const next = {
      ...original,
      owner: transition === 'account' ? 'fixture-second' : first.owner,
      name: 'Second consumer',
    };
    const endpoint = `/api/v1/bots/${original.bot_id}`;
    let switched = false;
    let holdPreviousRead = false;
    const previousReadStarted = gate();
    const previousRead = gate();
    const newReadStarted = gate();
    const newRead = gate();

    await page.route('**/auth/session', (route) =>
      route.fulfill({
        json: {
          authenticated: true,
          subject: switched ? next.owner : first.owner,
          display_name: switched ? 'Second account view' : 'First account view',
          capabilities:
            switched && transition === 'capability'
              ? ['manage_own_bots', 'manage_own_profiles']
              : ['manage_own_bots'],
        },
      }),
    );
    await page.route(/\/api\/v1\/bots\?/, (route) =>
      route.fulfill({ json: { items: [], next_after: null } }),
    );
    await page.route(`**${endpoint}`, async (route) => {
      const result = switched ? next : first;
      if (switched) {
        newReadStarted.resolve();
        await newRead.promise;
      } else if (holdPreviousRead) {
        previousReadStarted.resolve();
        await previousRead.promise;
      }
      await route.fulfill({ json: result });
    });

    try {
      await page.goto(`/bots/${original.bot_id}`);
      const previous = page.getByRole('heading', { name: first.name, exact: true });
      await expect(previous).toBeVisible();
      holdPreviousRead = true;
      await page.getByRole('button', { name: 'Refresh status' }).click();
      await previousReadStarted.promise;
      switched = true;
      await page.evaluate(() => window.dispatchEvent(new Event('focus')));
      await newReadStarted.promise;
      await expect(previous).toHaveCount(0);
      previousRead.resolve();
      newRead.resolve();
      await expect(page.getByRole('heading', { name: next.name, exact: true })).toBeVisible();
      await expect(previous).toHaveCount(0);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    } finally {
      previousRead.resolve();
      newRead.resolve();
    }
  });
}
