import { expect, test, type Page } from '@playwright/test';
import type { Bot } from '../src/api-client/index';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { emulateHidden } from './fe-auth-reads.fixture';

async function openConsumer(page: Page, botId: Bot['bot_id']) {
  const endpoint = `/api/v1/bots/${botId}`;
  const initial = page.waitForResponse(
    (response) => new URL(response.url()).pathname === endpoint && response.ok(),
  );
  await Promise.all([initial, page.goto(`/bots/${botId}`)]);
}

// A repeated focus event on an already visible page is not an account change.
async function returnToConsumer(page: Page) {
  await emulateHidden(page, true);
  const verification = page.waitForResponse('**/auth/session');
  await emulateHidden(page, false);
  return verification;
}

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
      await openConsumer(page, original.bot_id);
      const previous = page.getByRole('heading', { name: first.name, exact: true });
      await expect(previous).toBeVisible();
      holdPreviousRead = true;
      await page.getByRole('button', { name: 'Refresh status' }).click();
      await previousReadStarted.promise;
      switched = true;
      expect((await returnToConsumer(page)).status()).toBe(200);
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

test('LOCAL a new account can open Consumer detail while the previous account is rate limited', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const original = recorded<Bot>('bots.json', 'bots-get-success');
  const next = { ...original, owner: 'fixture-next', name: 'Next account consumer' };
  const endpoint = `/api/v1/bots/${original.bot_id}`;
  let switched = false;
  let previousReads = 0;
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: switched ? next.owner : 'fixture-previous',
        capabilities: ['manage_own_bots'],
      },
    }),
  );
  await page.route(/\/api\/v1\/bots\?/, (route) =>
    route.fulfill({ json: { items: [], next_after: null } }),
  );
  await page.route(`**${endpoint}`, (route) => {
    if (switched) return route.fulfill({ json: next });
    previousReads++;
    return route.fulfill({
      status: 429,
      headers: { 'Retry-After': '60' },
      json: { code: 'rate_limited', message: 'Try again later' },
    });
  });

  const limited = page.waitForResponse(
    (response) => response.url().endsWith(endpoint) && response.status() === 429,
  );
  await page.goto(`/bots/${original.bot_id}`);
  await limited;
  switched = true;
  expect((await returnToConsumer(page)).status()).toBe(200);
  await expect(page.getByRole('heading', { name: next.name, exact: true })).toBeVisible();
  expect(previousReads).toBe(1);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL consumer reads pause during an auth outage and resume after verification', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const bot = { ...recorded<Bot>('bots.json', 'bots-get-success'), owner: 'fixture-owner' };
  const endpoint = `/api/v1/bots/${bot.bot_id}`;
  let unavailable = false;
  let reads = 0;
  await page.route('**/auth/session', (route) =>
    unavailable
      ? route.fulfill({ status: 503, json: { code: 'service_unavailable' } })
      : route.fulfill({
          json: {
            authenticated: true,
            subject: bot.owner,
            capabilities: ['manage_own_bots'],
          },
        }),
  );
  await page.route(/\/api\/v1\/bots\?/, (route) =>
    route.fulfill({ json: { items: [], next_after: null } }),
  );
  await page.route(`**${endpoint}`, (route) => {
    reads++;
    return route.fulfill({ json: bot });
  });
  await page.clock.install();
  await openConsumer(page, bot.bot_id);
  const heading = page.getByRole('heading', { name: bot.name, exact: true });
  await expect(heading).toBeVisible();
  unavailable = true;
  expect((await returnToConsumer(page)).status()).toBe(503);
  await expect(heading).toHaveCount(0);
  const readsDuringOutage = reads;
  await page.clock.runFor(6_000);
  expect(reads).toBe(readsDuringOutage);

  unavailable = false;
  const recovery = page.waitForResponse('**/auth/session');
  await page.clock.runFor(4_000);
  expect((await recovery).status()).toBe(200);
  await expect(heading).toBeVisible();
  await expect.poll(() => reads).toBe(readsDuringOutage + 1);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
