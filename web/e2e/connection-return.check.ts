import { test, expect } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { subscriptionService } from '../src/connections/client';

test('LOCAL Connect all reuses the returned popup and resumes the pending message once', async ({
  page,
  context,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        capabilities: ['view_details', 'view_history', 'interact'],
        revalidate_at: null,
        policy_revision: 1,
      },
    }),
  );
  const services = ['api-github', 'ornn-api'];
  const connected = new Set<string>();
  const starts: string[] = [];
  const messages: unknown[] = [];
  let releaseVerification = false;
  let requireConnections = false;
  const popups: unknown[] = [];
  page.on('popup', (popup) => popups.push(popup));

  // Isolated identity fixture: these requests never reach NyxID or another server.
  await context.route('https://identity.example.test/**', async (route) => {
    const url = new URL(route.request().url());
    const service = url.pathname.split('/').at(-1)!;
    expect(services).toContain(service);
    if (url.pathname.startsWith('/complete/')) {
      connected.add(service);
      return route.fulfill({
        status: 302,
        headers: { location: `${baseURL}/connection-return?status=completed` },
      });
    }
    return route.fulfill({
      contentType: 'text/html',
      body: `<!doctype html><title>Local sign-in</title><a href="/complete/${service}">Complete connection</a>`,
    });
  });
  await context.route('**/auth/session', (route) =>
    route.fulfill({ json: { authenticated: false } }),
  );
  await page.route('**/auth/connections/**', async (route) => {
    const action = new URL(route.request().url()).pathname.split('/').at(-1);
    const body = route.request().postDataJSON();
    if (action === 'start') {
      starts.push(body.service_id);
      return route.fulfill({
        json: {
          owner: 'local-owner',
          service_id: body.service_id,
          intent_id: body.intent_id,
          hosted_url: `https://identity.example.test/connect/${body.service_id}`,
          expires_at: new Date(Date.now() + 600000).toISOString(),
        },
      });
    }
    expect(action).toBe('check');
    return route.fulfill({
      json: {
        owner: 'local-owner',
        ready: !requireConnections || (releaseVerification && connected.size === services.length),
        checked_at: localTime,
        services: services.map((service) => ({
          service,
          display_name: service,
          kind: 'nyxid',
          state:
            !requireConnections || (releaseVerification && connected.has(service))
              ? 'satisfied'
              : 'missing',
          connection_mode: 'hosted',
        })),
      },
    });
  });
  await page.route('**/api/v1/agui/run', async (route) => {
    const request = route.request().postDataJSON();
    messages.push(request);
    return route.fulfill({
      contentType: 'text/event-stream',
      body: ['RUN_STARTED', 'RUN_FINISHED']
        .map(
          (type) =>
            `data: ${JSON.stringify({ type, threadId: request.threadId, runId: request.runId })}\n\n`,
        )
        .join(''),
    });
  });

  await page.goto('/agents/agt_contract');
  await page.getByRole('textbox', { name: 'Message', exact: true }).fill('Keep my pending message');
  await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
  requireConnections = true;
  await page.getByRole('button', { name: 'Send message', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Connect your accounts' });
  await expect(
    dialog.getByText('Your requested action continues automatically after verification.'),
  ).toBeVisible();
  const popupPromise = page.waitForEvent('popup');
  await dialog.getByRole('button', { name: 'Connect all', exact: true }).click();
  const popup = await popupPromise;
  await popup.getByRole('link', { name: 'Complete connection' }).click();
  await expect(popup.getByText('Returning to CMA', { exact: true })).toBeVisible();
  // Delay the authoritative result beyond the old 50 ms automatic-close timer.
  await popup.waitForTimeout(250);
  expect(popup.isClosed()).toBe(false);
  expect(messages).toEqual([]);
  releaseVerification = true;
  await expect(popup).toHaveURL('https://identity.example.test/connect/ornn-api');
  await popup.getByRole('link', { name: 'Complete connection' }).click();
  await expect.poll(() => popup.isClosed()).toBe(true);
  await expect(dialog).toHaveCount(0);
  await expect.poll(() => messages.length).toBe(1);
  expect(starts).toEqual(services);
  expect(popups).toHaveLength(1);
  expect(messages[0]).toMatchObject({
    messages: [{ role: 'user', content: 'Keep my pending message' }],
  });
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

for (const scenario of ['authorization failure', 'blocked popup'] as const) {
  test(`LOCAL separate authorization corrects continuation guidance on ${scenario}`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    let ready = true;
    let authorizations = 0;
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
      route.fulfill({
        json: {
          capabilities: ['view_details', 'view_history', 'interact'],
          revalidate_at: null,
          policy_revision: 1,
        },
      }),
    );
    await page.route('**/auth/connections/check', (route) =>
      route.fulfill({
        json: {
          owner: 'local-owner',
          ready,
          checked_at: localTime,
          service_authorization_recovery: true,
          services: [
            {
              service: 'fixture-registry',
              display_name: 'Example Skill Registry',
              kind: 'nyxid',
              state: ready ? 'satisfied' : 'missing',
              connection_mode: 'hosted',
            },
          ],
        },
      }),
    );
    await page.route('**/auth/service-authorization/start', (route) => {
      authorizations++;
      return route.fulfill({ status: 503, json: { detail: 'Authorization unavailable' } });
    });
    if (scenario === 'blocked popup') await page.addInitScript(() => (window.open = () => null));
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
    await page.addInitScript(() => localStorage.setItem('cma:appearance', 'light'));
    await page.goto('/agents/agt_contract');
    const input = page.getByRole('textbox', { name: 'Message', exact: true });
    await input.fill('Keep my draft while I connect accounts');
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    await expect(send).toBeEnabled();
    ready = false;
    await send.click();
    const dialog = page.getByRole('dialog', { name: 'Connect your accounts' });
    const automatic = dialog.getByText(
      '"Connect all" continues your requested action automatically.',
    );
    await expect(dialog.getByRole('button', { name: 'Connect all', exact: true })).toBeVisible();
    await expect(automatic).toBeVisible();
    await dialog.getByRole('button', { name: 'Authorize required services' }).click();
    await expect(dialog.getByText('After authorizing, retry your original action.')).toBeInViewport(
      { ratio: 1 },
    );
    await expect(automatic).toHaveCount(0);
    await expect(dialog.getByRole('alert')).toContainText('Your draft is still here.');
    if (scenario === 'blocked popup')
      await page.screenshot({ path: info.outputPath('authorization-guidance-390.png') });
    expect(authorizations).toBe(scenario === 'blocked popup' ? 0 : 1);
    await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(input).toHaveValue('Keep my draft while I connect accounts');
    expect(boundary.writes).toEqual([]);
  });
}

for (const [width, height] of [
  [1440, 900],
  [390, 844],
  [320, 568],
  [568, 280],
  [568, 295],
  [568, 320],
] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL connection dialog fits and scrolls at ${width}x${height} in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      let stage: 'ready' | 'new' | 'partial' = 'ready';
      const starts: unknown[] = [];
      const draft = 'Keep my draft while I connect accounts';
      await boundary.route(page, baseURL!);
      await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
        route.fulfill({
          json: {
            capabilities: ['view_details', 'view_history', 'interact'],
            revalidate_at: null,
            policy_revision: 1,
          },
        }),
      );
      await page.route('**/auth/connections/check', (route) =>
        route.fulfill({
          json: {
            owner: 'local-owner',
            ready: stage === 'ready',
            checked_at: localTime,
            service_authorization_recovery: true,
            services: [
              {
                service: 'fixture-registry',
                display_name: 'Example Skill Registry',
                kind: 'nyxid',
                state: stage === 'new' ? 'missing' : 'satisfied',
                connection_mode: 'hosted',
              },
              {
                service: subscriptionService,
                display_name: 'ChatGPT',
                kind: 'codex',
                state: stage === 'ready' ? 'satisfied' : 'missing',
                connection_mode: 'hosted',
              },
            ],
          },
        }),
      );
      await page.route('**/auth/connections/start', (route) => {
        starts.push(route.request().postDataJSON());
        return route.fulfill({
          status: 400,
          json: { detail: 'Sign-in could not start. Please try again.' },
        });
      });
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      await page.goto('/agents/agt_contract');
      const input = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await input.fill(draft);
      await expect(send).toBeEnabled();
      stage = 'new';
      await send.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Connect your accounts' });
      const list = dialog.getByRole('region', { name: 'Required connections' });
      const close = dialog.getByRole('button', { name: 'Close', exact: true });
      const cancel = dialog.getByRole('button', { name: 'Cancel', exact: true });
      const authorize = dialog.getByRole('button', { name: 'Authorize required services' });
      const connect = dialog.getByRole('button', { name: 'Connect all', exact: true });
      const service = list.getByText('Example Skill Registry', { exact: true });
      const model = list.getByText('Your ChatGPT subscription', { exact: true });
      const capture = (state: string) =>
        page.screenshot({
          path: info.outputPath(`connect-${width}x${height}-${theme}-${state}.png`),
        });
      await expect(list.getByText('0 of 2 connections verified')).toBeVisible();
      await expect(close).toBeFocused();
      expect(await list.evaluate((element) => element.scrollWidth === element.clientWidth)).toBe(
        true,
      );
      const box = await dialog.boundingBox();
      expect(box?.y).toBeGreaterThanOrEqual(15);
      expect((box?.y ?? height) + (box?.height ?? height)).toBeLessThanOrEqual(height - 15);
      if (height <= 480) {
        await expect(service).toBeInViewport();
        await expect(connect).not.toBeInViewport();
        await expect(list).toHaveAttribute('tabindex', '-1');
        await capture('opening');
        await model.scrollIntoViewIfNeeded();
        await expect(model).toBeInViewport({ ratio: 1 });
        expect(await dialog.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
        expect(await list.evaluate((element) => element.scrollTop)).toBe(0);
        await capture('services');
        await connect.scrollIntoViewIfNeeded();
      } else if (width >= 390) {
        await expect
          .poll(() => list.evaluate((element) => element.scrollHeight === element.clientHeight))
          .toBe(true);
        await expect(service).toBeInViewport({ ratio: 1 });
        await expect(model).toBeInViewport({ ratio: 1 });
        await page.keyboard.press('Tab');
        await expect(authorize).toBeFocused();
      }
      await expect(cancel).toBeInViewport({ ratio: 1 });
      await expect(authorize).toBeInViewport({ ratio: 1 });
      await expect(connect).toBeInViewport({ ratio: 1 });
      await capture('new');
      if (width === 320) {
        await page.setViewportSize({ width, height: 500 });
        await expect
          .poll(() => list.evaluate((element) => element.scrollHeight > element.clientHeight))
          .toBe(true);
        await expect(list).toHaveAttribute('tabindex', '0');
        await close.focus();
        await page.keyboard.press('Tab');
        await expect(list).toBeFocused();
        await page.keyboard.press('End');
        await expect.poll(() => list.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
        await expect(model).toBeInViewport({ ratio: 1 });
        await page.setViewportSize({ width, height });
      }
      await cancel.press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(input).toHaveValue(draft);
      expect(starts).toEqual([]);

      stage = 'partial';
      const connectAccounts = page.getByRole('button', { name: 'Connect accounts', exact: true });
      await connectAccounts.or(send).filter({ visible: true }).first().press('Enter');
      await expect(list.getByText('1 of 2 connections verified')).toBeVisible();
      await expect(close).toBeFocused();
      await expect(list.getByText('Connected', { exact: true })).toBeVisible();
      await capture('partial');
      const signIn = dialog.getByRole('button', {
        name: 'Sign in to your ChatGPT subscription',
        exact: true,
      });
      await signIn.press('Enter');
      await expect(list.getByRole('alert')).toBeAttached();
      const alert = list.getByRole('alert');
      await alert.scrollIntoViewIfNeeded();
      await expect(alert).toBeInViewport();
      if (width === 320) {
        const row = service.locator('../../..');
        await row.scrollIntoViewIfNeeded();
        await expect(row).toBeInViewport({ ratio: 1 });
        await expect(alert).toBeInViewport({ ratio: 1 });
      }
      await capture('error');
      expect(starts).toEqual([expect.objectContaining({ service_id: subscriptionService })]);
      await cancel.press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(input).toHaveValue(draft);
      expect(boundary.writes).toEqual([]);
    });
  }
}
