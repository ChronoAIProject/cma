import { expect, test } from '@playwright/test';
import type { Bot } from '../src/api-client/index';
import { LocalStartup, recorded } from './agent-startup-fixtures';

test('LOCAL consumer creation uses the same request after an uncertain response', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const name = 'Fixture consumer';
  const owner = 'fixture-owner';
  const bot = { ...recorded<Bot>('bots.json', 'bots-get-success'), owner, name };
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: { authenticated: true, subject: owner, capabilities: ['manage_own_bots'] },
    }),
  );
  await page.route('**/api/v1/bots/connections', (route) =>
    route.fulfill({ json: [{ connection_ref: 'fixture-connection', label: 'Research channel' }] }),
  );
  await page.route('**/api/v1/bots?*', (route) =>
    route.fulfill({ json: { items: [], next_after: null } }),
  );
  await page.route(`**/api/v1/bots/${bot.bot_id}`, (route) => route.fulfill({ json: bot }));
  const commands: { key: string | null; body: unknown }[] = [];
  await page.route('**/api/v1/bots', async (route) => {
    const request = route.request();
    expect(request.method()).toBe('POST');
    commands.push({
      key: await request.headerValue('idempotency-key'),
      body: request.postDataJSON(),
    });
    if (commands.length === 1) return route.abort('failed');
    return route.fulfill({ status: 201, json: bot });
  });
  await page.goto('/bots/new');
  const wizard = page.getByRole('region', { name: 'New consumer' });
  const input = wizard.getByLabel('Consumer name', { exact: true });
  await input.fill(name);
  await wizard.getByRole('button', { name: 'Event Gateway connection', exact: true }).click();
  await page.getByRole('option', { name: 'Research channel', exact: true }).click();
  await input.press('Enter');
  await expect(wizard.getByRole('heading', { name: 'Configure the Agent inline' })).toBeVisible();
  await wizard.getByRole('button', { name: 'Continue' }).click();
  await wizard.getByRole('button', { name: 'Admission policy' }).click();
  await page.getByRole('option', { name: 'Private chats only', exact: true }).click();
  await wizard.getByRole('button', { name: 'Continue' }).click();
  await wizard.getByRole('button', { name: 'Create consumer' }).press('Enter');
  await expect(wizard.getByRole('button', { name: 'Recover creation' })).toBeVisible();
  expect(commands).toHaveLength(1);
  await wizard.getByRole('button', { name: 'Recover creation' }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  expect(commands).toHaveLength(2);
  expect(commands[0]!.key).toBeTruthy();
  expect(commands[1]).toEqual(commands[0]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
