import { expect, test } from '@playwright/test';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { channelCapabilities, gatewaySession } from '../build/fixtures/eventGateway';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL denied Agent deep link from Event Gateway at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const agentPath = '/agents/agt_denied';
      const agentRead = `/api/v1${agentPath}`;
      await page.setViewportSize({ width, height: 850 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      await boundary.route(page, baseURL!);
      await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
        const { pathname } = new URL(route.request().url());
        expect(route.request().method()).toBe('GET');
        if (pathname.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
        if (pathname.endsWith('/v1/channel-capabilities'))
          return route.fulfill({ json: channelCapabilities });
        expect(pathname).toMatch(/\/v1\/(channels|connections)$/);
        return route.fulfill({ json: { items: [], next_cursor: null } });
      });
      await page.route(`${baseURL}/api/v1/bots`, (route) =>
        route.fulfill({ json: { items: [], next_after: null } }),
      );
      const accessRead = '/api/v1/resource-access/agent/agt_denied';
      await page.route(
        (url) => url.origin === baseURL && [agentRead, accessRead].includes(url.pathname),
        (route) => {
          expect(route.request().method()).toBe('GET');
          return route.fulfill({
            status: 404,
            contentType: 'application/problem+json',
            json: recorded('agents.json', 'agent-missing'),
          });
        },
      );
      await page.goto('/event-gateway');
      const gatewayHeading = page.getByRole('heading', { name: 'Connect events to action' });
      await expect(gatewayHeading).toBeVisible();
      const denial = page.waitForResponse(
        (response) => new URL(response.url()).pathname === agentRead && response.status() === 404,
      );
      await page.goto(agentPath);
      await denial;

      await expect(page).toHaveURL(agentPath);
      const heading = page.getByRole('heading', { name: 'Task unavailable in this account' });
      await expect(heading).toBeFocused();
      await expect(gatewayHeading).toHaveCount(0);
      await expect(page.getByRole('navigation', { name: 'Event Gateway navigation' })).toHaveCount(
        0,
      );
      await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Sandbox details' })).toHaveCount(0);
      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).click();
      await expect(page.getByRole('navigation', { name: 'Services' })).toBeVisible();
      await page.screenshot({
        path: info.outputPath('task-unavailable.png'),
        animations: 'disabled',
      });

      await page.goBack();
      await expect(page).toHaveURL(`${baseURL}/event-gateway`);
      await expect(gatewayHeading).toBeVisible();
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}

for (const target of ['previous account task', 'missing task'] as const) {
  test(`LOCAL a second account sees a neutral unavailable page for a ${target}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    const priorTitle = 'Private task in the first account';
    const accountA = 'First account';
    const accountB = 'Second account';
    boundary.agent = { ...boundary.agent, title: priorTitle };
    const agentPath = `/agents/${boundary.agent.id}`;
    const taskId = target === 'missing task' ? 'agt_missing' : boundary.agent.id;
    const taskPath = `/agents/${taskId}`;
    let viewer = accountA;
    await boundary.route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({
        json: {
          authenticated: true,
          subject: viewer === accountA ? 'local-owner' : 'second-owner',
          display_name: viewer,
          capabilities: ['use_own_sandboxes'],
        },
      }),
    );
    for (const id of new Set([boundary.agent.id, taskId])) {
      const canRead = () => viewer === accountA && id === boundary.agent.id;
      await page.route(`**/api/v1/resource-access/agent/${id}`, (route) => {
        if (canRead()) return route.fallback();
        return route.fulfill({
          status: 404,
          contentType: 'application/problem+json',
          json: { status: 404, code: 'resource_not_found', detail: 'Resource not found.' },
        });
      });
      await page.route(`**/api/v1/agents/${id}`, (route) => {
        if (canRead()) return route.fallback();
        return route.fulfill({
          status: 404,
          contentType: 'application/problem+json',
          json: recorded('agents.json', 'agent-missing'),
        });
      });
    }
    await page.route('**/api/v1/agents/provenance?*', (route) =>
      route.fulfill({ json: { items: [] } }),
    );

    await page.goto('/agent-manager');
    await page.goto(agentPath);
    await expect(page.getByRole('heading', { name: priorTitle, exact: true })).toBeVisible();
    await page.getByRole('textbox', { name: 'Message', exact: true }).fill('Private draft');
    if (taskPath !== agentPath) await page.goto(taskPath);

    viewer = accountB;
    await page.reload();
    await expect(page).toHaveURL(taskPath);
    await expect(page.getByRole('button', { name: `Account menu for ${accountB}` })).toBeVisible();
    const main = page.getByRole('main');
    const heading = main.getByRole('heading', { name: 'Task unavailable in this account' });
    await expect(heading).toBeFocused();
    await expect(page).toHaveTitle('Task unavailable in this account · CMA');
    await expect(main).not.toContainText(priorTitle);
    await expect(main.getByRole('textbox', { name: 'Message', exact: true })).toHaveCount(0);
    const personal = main.getByRole('link', { name: 'Go to Personal' });
    await expect(personal).toHaveAttribute('href', '/agents');
    await personal.press('Enter');
    await expect(page).toHaveURL('/agents');
    await expect(main.getByRole('heading', { name: 'Personal tasks' })).toBeFocused();

    await page.goBack();
    if (target === 'missing task') {
      await expect(page).toHaveURL(agentPath);
      await expect(heading).toBeVisible();
    } else {
      await expect(page).toHaveURL('/agent-manager');
      await expect(heading).toHaveCount(0);
    }
    await expect(main).not.toContainText(priorTitle);
    await expect(main.getByText('Private draft', { exact: true })).toHaveCount(0);
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
