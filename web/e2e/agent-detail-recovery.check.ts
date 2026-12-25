import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { expectNoShadow, expectShadow } from './helpers/shadow';

const title = 'Example Agent';

for (const width of [390, 1440]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Agent detail recovers at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const agentId = boundary.agent.id;
      const detailPath = `/agents/${agentId}`;
      let unavailable = true;
      let workspaceUnavailable = true;
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await page.route('**/api/v1/agents/provenance?*', (route) =>
        route.fulfill({
          json: {
            items: [
              {
                agent_id: agentId,
                title,
                status: 'ready',
                creation_origin: 'manual',
                created_at: localTime,
                updated_at: localTime,
              },
            ],
          },
        }),
      );
      await page.route(`**/api/v1${detailPath}`, (route) =>
        unavailable
          ? route.fulfill({
              status: 503,
              json: { code: 'agent_read_unavailable', detail: agentId },
            })
          : route.fulfill({ json: { ...boundary.agent, title } }),
      );
      await page.route(`**/api/v1/workspaces/${boundary.workspace.id}`, (route) =>
        workspaceUnavailable
          ? route.fulfill({
              status: 409,
              json: { code: 'conflict', detail: boundary.workspace.id },
            })
          : route.fallback(),
      );

      await page.goto('/agents');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.getByRole('link', { name: title, exact: true }).press('Enter');
      await expect(page).toHaveURL(detailPath);
      const main = page.getByRole('main');
      const failure = main.getByRole('alert');
      const heading = failure.getByRole('heading', { name: 'Agent unavailable' });
      const retry = main.getByRole('button', { name: 'Try again', exact: true });
      const back = main.getByRole('button', { name: 'Back to Agents' });
      await expect(heading).toBeFocused({ timeout: 2500 });
      await expect(failure).toMatchAriaSnapshot(`
        - alert:
          - /children: equal
          - heading "Agent unavailable" [level=1]
      `);
      await expect(heading).toHaveCSS('outline-style', 'none');
      await expectNoShadow(heading);
      await expect(failure).not.toContainText(agentId);
      await expect(retry).toBeInViewport();
      await expect(back).toBeInViewport();
      if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).press('Enter');
      await expect(page.getByRole('button', { name: /Account menu for/ })).toBeVisible();
      await page.reload();
      await expect(heading).toBeFocused();
      const panel = failure.locator('..');
      const pane = main.locator('.agent-surface').filter({
        has: page.getByRole('heading', { name: 'Agent unavailable' }),
      });
      const [paneBox, panelBox] = await Promise.all([pane.boundingBox(), panel.boundingBox()]);
      if (!paneBox || !panelBox) throw new Error('Missing Agent failure layout');
      expect(
        Math.abs(paneBox.x + paneBox.width / 2 - panelBox.x - panelBox.width / 2),
      ).toBeLessThanOrEqual(1);
      expect(
        Math.abs(paneBox.y + paneBox.height / 2 - panelBox.y - panelBox.height / 2),
      ).toBeLessThanOrEqual(1);
      await page.screenshot({ path: info.outputPath('agent-unavailable.png') });
      unavailable = false;
      const bootstrap = page.waitForResponse(
        (response) =>
          new URL(response.url()).pathname === `/api/v1/workspaces/${boundary.workspace.id}` &&
          response.status() === 409,
      );
      await retry.press('Enter');
      await bootstrap;
      await expect(heading).toBeFocused();
      await expect(failure).not.toContainText(boundary.workspace.id);
      await page.keyboard.press('Tab');
      await expect(retry).toBeFocused();
      await expectShadow(retry);
      await page.keyboard.press('Tab');
      await expect(back).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL('/agents');
      const row = page.getByRole('link', { name: title, exact: true });
      await row.press('Enter');
      await expect(heading).toBeFocused();
      workspaceUnavailable = false;
      await retry.press('Enter');
      await expect(main.getByRole('heading', { name: title, exact: true })).toBeVisible();
      expect(boundary.errors).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });

    test(`LOCAL Inventory Refresh recovers a re-granted Agent at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const agentId = boundary.agent.id;
      const detailPath = `/agents/${agentId}`;
      let detailReads = 0;
      let regranted = false;
      let releaseDetail!: () => void;
      const heldDetail = new Promise<void>((resolve) => {
        releaseDetail = resolve;
      });
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await page.route('**/api/v1/agents/provenance?*', (route) =>
        route.fulfill({
          json: {
            items: [
              {
                agent_id: agentId,
                title,
                status: 'ready',
                creation_origin: 'manual',
                created_at: localTime,
                updated_at: localTime,
              },
            ],
          },
        }),
      );
      await page.route(`**/api/v1${detailPath}`, async (route) => {
        detailReads++;
        if (!regranted)
          return route.fulfill({
            status: 404,
            json: { code: 'resource_not_found', detail: agentId },
          });
        await heldDetail;
        return route.fulfill({ json: { ...boundary.agent, title } });
      });

      try {
        await page.goto('/agents');
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const main = page.getByRole('main');
        const row = main.getByRole('link', { name: title, exact: true });
        await row.press('Enter');
        await expect(page).toHaveURL(detailPath);
        await expect(
          main.getByRole('heading', { name: 'Task unavailable in this account' }),
        ).toBeFocused();
        await main.getByRole('link', { name: 'Go to Personal' }).press('Enter');
        await expect(page).toHaveURL('/agents');
        const withdrawn = async () => {
          await expect(row).toHaveCount(0);
          await expect(page.locator('body')).not.toContainText(title);
          await expect(page.locator('body')).not.toContainText(agentId);
          await expect(
            page.locator(
              `[title*="${title}"], [aria-label*="${title}"], [aria-description*="${title}"], [href*="${agentId}"], [aria-label*="${agentId}"], [aria-description*="${agentId}"], [title*="${agentId}"]`,
            ),
          ).toHaveCount(0);
          await expect(page).not.toHaveTitle(new RegExp(title));
          await expect(page).not.toHaveTitle(new RegExp(agentId));
        };
        await withdrawn();

        const refresh = main.getByRole('button', { name: 'Refresh', exact: true });
        const before = detailReads;
        await refresh.press('Enter');
        const settled = main.getByText('Agent inventory refreshed.', { exact: true });
        await expect(settled).toHaveCount(1);
        expect(detailReads).toBe(before + 1);
        await expect(refresh).toBeFocused();
        await withdrawn();

        regranted = true;
        await refresh.press('Enter');
        await expect.poll(() => detailReads).toBe(before + 2);
        await withdrawn();
        await expect(refresh).toBeFocused();
        releaseDetail();
        await expect(row).toBeVisible();
        await expect(refresh).toBeFocused();
        await row.press('Enter');
        await expect(page).toHaveURL(detailPath);
        await expect(main.getByRole('heading', { name: title, exact: true })).toBeVisible();
        expect(boundary.errors).toEqual([]);
        expect(boundary.writes).toEqual([]);
      } finally {
        releaseDetail();
      }
    });
  }
}

test('LOCAL a paused Agent reloads and retries a failed read without resuming its Sandbox', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.sandbox = { ...boundary.sandbox, status: 'paused' };
  boundary.agent = {
    ...boundary.agent,
    title: 'Paused task',
    status: 'paused',
    sandbox: { ...boundary.agent.sandbox, status: 'paused' },
  };
  await boundary.route(page, baseURL!);
  const path = `/agents/${boundary.agent.id}`;
  const main = page.getByRole('main');
  const ready = main.getByRole('heading', { name: 'Paused task', exact: true });
  await page.goto(path);
  await expect(ready).toBeVisible();
  await page.reload();
  await expect(ready).toBeVisible();

  const readPath = `/api/v1${path}`;
  await page.route(
    `**${readPath}`,
    (route) => route.fulfill({ status: 409, json: { code: 'conflict' } }),
    { times: 1 },
  );
  await page.reload();
  await expect(main.getByRole('heading', { name: 'Agent unavailable' })).toBeFocused();
  const recovered = page.waitForResponse(
    (response) => new URL(response.url()).pathname === readPath && response.ok(),
  );
  await main.getByRole('button', { name: 'Try again', exact: true }).press('Enter');
  await recovered;
  await expect(ready).toBeVisible();
  await expect(main.getByText('Paused', { exact: true }).first()).toBeVisible();
  expect(boundary.writes).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL a failed Agent render can be retried without losing Agent Manager', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/telemetry/browser', (route) => route.fulfill({ status: 204 }));
  await page.addInitScript(() => {
    const observe = ResizeObserver.prototype.observe;
    ResizeObserver.prototype.observe = function (target, options) {
      if (target.matches('.agent-surface__conversation')) {
        if (sessionStorage.getItem('fixture-agent-render-recovered') === null)
          throw new Error('Synthetic Agent detail setup failure');
      }
      return observe.call(this, target, options);
    };
  });
  await page.goto(`/agents/${boundary.agent.id}`);
  const main = page.getByRole('main');
  const heading = main.getByRole('heading', { name: 'Agent unavailable' });
  await expect(heading).toBeFocused({ timeout: 3000 });
  await expect(main.getByRole('alert')).not.toContainText('Synthetic Agent detail setup failure');
  await expect(page.getByRole('button', { name: /Account menu for/ })).toBeVisible();
  await page.reload();
  await expect(heading).toBeFocused();
  await page.evaluate(() => sessionStorage.setItem('fixture-agent-render-recovered', 'true'));
  await page.keyboard.press('Tab');
  await expect(main.getByRole('button', { name: 'Try again' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(main.getByRole('textbox')).toBeVisible();
  await expect(main.getByRole('alert')).toHaveCount(0);
  expect(boundary.writes).toEqual([]);
});
