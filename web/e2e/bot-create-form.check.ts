import { expect, test } from '@playwright/test';
import type { Bot } from '../src/api-client/index';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { routeHistoryBot } from './bot-history.fixture';
import { expectShadow } from './helpers/shadow';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Consumer connection options use a separate popup at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await new LocalStartup().route(page, baseURL!);
      await routeHistoryBot(page);
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      await page.goto('/bots/new');
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);

      const wizard = page.getByRole('region', { name: 'New consumer', exact: true });
      await wizard.getByLabel('Consumer name', { exact: true }).fill('History consumer');
      const trigger = wizard.getByRole('button', { name: 'Event Gateway connection', exact: true });
      await trigger.press('Enter');
      const option = page.getByRole('option', { name: 'Research channel', exact: true });
      const popup = page.locator('.picker__popup').filter({ has: option });
      await expect(popup).toBeInViewport({ ratio: 1 });
      await expect(popup).toHaveCSS('background-color', /^rgb\(/);
      await expect(popup).toHaveCSS('border-color', /^rgb\(/);
      await expectShadow(popup);
      await expect(option).toHaveCSS('min-height', '40px');
      await expect(
        popup.getByRole('button', { name: 'Refresh Event Gateway connections' }),
      ).toHaveCount(0);
      await expect(
        wizard.getByText('Complete a channel connection in Event Gateway, then refresh this list.'),
      ).toBeVisible();

      await option.click();
      await expect(popup).toBeHidden();
      await expect(trigger).toHaveText('Research channel');
      await expect(trigger).toBeFocused();
      await expect(
        wizard.getByRole('button', { name: 'Refresh Event Gateway connections' }),
      ).toBeVisible();
    });
  }
}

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

  const consumers = page.getByRole('link', { name: 'Consumers', exact: true });
  const prompt = page.getByRole('dialog', { name: 'Leave with creation unconfirmed?' });
  await consumers.click();
  await expect(prompt).toBeVisible();
  await prompt.getByRole('button', { name: 'Stay' }).click();
  await expect(wizard.getByRole('button', { name: 'Recover creation' })).toBeEnabled();

  const reloadWarning = page.waitForEvent('dialog');
  const reloading = page.reload();
  const warning = await reloadWarning;
  expect(warning.type()).toBe('beforeunload');
  await warning.accept();
  await reloading;
  await expect(wizard.getByRole('button', { name: 'Recover creation' })).toBeEnabled();

  await consumers.click();
  await prompt.getByRole('button', { name: 'Leave', exact: true }).click();
  await expect(page).toHaveURL(/\/bots$/);
  await page.goBack();
  await expect(page).toHaveURL(/\/bots\/new$/);
  expect(commands).toHaveLength(1);

  await wizard.getByRole('button', { name: 'Recover creation' }).click();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
  expect(commands).toHaveLength(2);
  expect(commands[0]!.key).toBeTruthy();
  expect(commands[1]).toEqual(commands[0]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
