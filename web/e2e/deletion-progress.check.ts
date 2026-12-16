import { registerDeletionStatusCases } from './redesign-deletion.cases';
import { expect, test, type Page } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { LocalStartup } from './agent-startup-fixtures';
import { navigation } from './resource-lifecycle.fixture';

const names = [
  'Synthetic research environment with a descriptive name '.repeat(4),
  '長期間の環境調査を行うための検証用作業環境'.repeat(8),
  '合成環境の長い名前 — Synthetic environment '.repeat(6),
];
const ids = names.map((_, index) => `sbx_fixture_${index}_${'long_identifier_'.repeat(5)}`);

async function routeDeletions(page: Page, fixture: LocalAgentV2) {
  const sandboxes = names.map((name, index) => ({
    ...fixture.boundary.sandbox,
    id: ids[index]!,
    name,
    status: index === 0 ? ('active' as const) : ('retiring' as const),
    workspaces: [],
    workspace_count: 0,
    agent_count: 0,
    worktree_count: 0,
  }));
  await page.addInitScript((id) => {
    localStorage.setItem(
      'cma:deletion:local-owner',
      JSON.stringify({
        key: 'synthetic-accepted-deletion',
        accepted: true,
        action: { kind: 'delete_sandbox', sandboxId: id },
      }),
    );
  }, ids[0]!);
  await page.route('**/api/v1/sandboxes**', (route) => {
    const url = new URL(route.request().url());
    if (route.request().method() !== 'GET') return route.fallback();
    if (url.pathname === '/api/v1/sandboxes')
      return route.fulfill({ json: { items: [fixture.boundary.sandbox, ...sandboxes] } });
    const sandbox = sandboxes.find((item) => url.pathname === `/api/v1/sandboxes/${item.id}`);
    if (sandbox) return route.fulfill({ json: sandbox });
    if (sandboxes.some((item) => url.pathname === `/api/v1/sandboxes/${item.id}/events`))
      return route.fulfill({ json: [] });
    return route.fallback();
  });
}

test('LOCAL the Environments deletion notice keeps whole words and reachable actions', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  const sandboxIds = Array.from({ length: 6 }, (_, index) => `sbx_notice_${index}`);
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await fixture.route(page, baseURL!);
  await page.addInitScript((ids) => {
    for (const sandboxId of ids)
      localStorage.setItem(
        `cma:deletion-requests:local-owner:${sandboxId}`,
        JSON.stringify({
          key: sandboxId,
          accepted: true,
          action: { kind: 'delete_sandbox', sandboxId },
        }),
      );
  }, sandboxIds);
  const sandboxes = sandboxIds.map((id) => ({
    ...fixture.sandbox,
    id,
    name: id,
    status: 'retiring',
    workspaces: [],
    workspace_count: 0,
    agent_count: 0,
    worktree_count: 0,
  }));
  await page.route('**/api/v1/sandboxes**', (route) => {
    const { pathname } = new URL(route.request().url());
    if (route.request().method() !== 'GET') return route.fallback();
    if (pathname === '/api/v1/sandboxes') return route.fulfill({ json: { items: sandboxes } });
    const sandbox = sandboxes.find(({ id }) => pathname === `/api/v1/sandboxes/${id}`);
    if (sandbox) return route.fulfill({ json: sandbox });
    return route.fallback();
  });
  await page.goto('/');
  await page
    .getByLabel('Navigation view')
    .getByRole('button', { name: 'Environments', exact: true })
    .click();
  const notice = page.getByRole('list', { name: 'Current notifications', exact: true });
  const status = notice.getByText('Deleting 6 environments', { exact: true });
  const view = notice.getByRole('button', { name: 'Deletion status', exact: true });
  const dismiss = notice.getByRole('button', { name: 'Dismiss notification', exact: true });
  await expect(status).toHaveText('Deleting 6 environments');
  await page.evaluate(() => document.fonts.ready);
  const assertFits = async () => {
    const bounds = (await notice.boundingBox())!;
    const viewport = page.viewportSize()!;
    expect(bounds.x).toBeGreaterThanOrEqual(0);
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(viewport.width);
    expect(bounds.y + bounds.height).toBeLessThanOrEqual(viewport.height);
  };
  await assertFits();
  await view.press('Enter');
  const progress = page.getByRole('dialog', { name: 'Deletion progress', exact: true });
  await expect(progress.getByRole('listitem')).toHaveCount(6);
  await page.keyboard.press('Escape');
  await expect(view).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(dismiss).toBeFocused();

  const resize = page.getByRole('separator', { name: 'Resize navigation' });
  for (const key of ['End', 'Home']) {
    await resize.press(key);
    await assertFits();
  }
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(status).toBeVisible();
  await assertFits();
  expect(fixture.writes).toEqual([]);
});

for (const [width, theme] of [
  [1440, 'light'],
  [390, 'dark'],
] as const) {
  test(`LOCAL five deletions share one compact notice at ${width}px`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    const requests = Array.from({ length: 5 }, (_, index) => ({
      key: `synthetic-aggregate-${index}`,
      accepted: true,
      action: { kind: 'delete_sandbox', sandboxId: `sbx_aggregate_${index}` },
    }));
    const sandboxes = requests.map(({ action }, index) => ({
      ...fixture.boundary.sandbox,
      id: action.sandboxId,
      name: `Research environment ${index + 1}`,
      status: 'retiring',
      workspaces: [],
      workspace_count: 0,
      worktree_count: 0,
      agent_count: 0,
    }));
    const terminal = new Set<string>();
    try {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL!);
      await page.route(/\/api\/v1\/sandboxes(?:\?|$)/, (route) =>
        route.fulfill({
          json: {
            items: [fixture.boundary.sandbox, ...sandboxes.filter(({ id }) => !terminal.has(id))],
          },
        }),
      );
      await page.addInitScript((pending) => {
        for (const request of pending)
          localStorage.setItem(
            `cma:deletion-requests:local-owner:${request.key}`,
            JSON.stringify(request),
          );
      }, requests);
      await page.route('**/api/v1/sandboxes/sbx_aggregate_**', (route) => {
        if (route.request().method() !== 'GET') return route.fallback();
        const path = new URL(route.request().url()).pathname;
        if (path.endsWith('/events')) return route.fulfill({ json: [] });
        const sandbox = sandboxes.find(({ id }) => path === `/api/v1/sandboxes/${id}`);
        if (!sandbox) return route.fallback();
        return route.fulfill({
          json: { ...sandbox, status: terminal.has(sandbox.id) ? 'retired' : sandbox.status },
        });
      });
      const notice = page.getByRole('list', { name: 'Current notifications', exact: true });
      const composer = page.getByRole('textbox', { name: 'Message', exact: true });
      await page.goto('/agents/agt_contract');
      await expect(composer).toBeEnabled();
      await expect(composer).toBeInViewport();
      await expect(notice).toContainText('Deleting 5 environments');
      await page.goto(`/sandboxes/${fixture.boundary.sandbox.id}`);
      await page.evaluate(
        (theme) => document.body.toggleAttribute('data-ds-dark-theme', theme === 'dark'),
        theme,
      );
      await expect(notice).toHaveCount(1);
      await expect(notice).toContainText('Deleting 5 environments');
      await expect(notice.getByRole('listitem')).toHaveCount(1);
      expect((await notice.getByRole('listitem').boundingBox())!.height).toBeLessThanOrEqual(
        width === 390 ? 110 : 100,
      );
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      ).toBe(true);
      await page.screenshot({ path: info.outputPath(`aggregate-${width}-${theme}.png`) });
      const open = notice.getByRole('button', { name: 'Deletion status', exact: true });
      await open.click();
      const list = page.getByRole('dialog', { name: 'Deletion progress', exact: true });
      await expect(list.getByRole('listitem')).toHaveCount(5);
      await page.keyboard.press('Escape');
      await expect(list).toHaveCount(0);
      await expect(open).toBeFocused();
      for (const [index, sandbox] of sandboxes.entries()) {
        await open.click();
        const row = list.getByRole('listitem').filter({ hasText: sandbox.name });
        await expect(row.getByText(sandbox.name, { exact: true })).toBeVisible();
        await expect(list).not.toContainText(sandbox.id);
        terminal.add(sandbox.id);
        await row.getByRole('button').click();
        await expect(list).toHaveCount(0);
        const completed = page.getByRole('dialog', { name: 'Sandbox deleted', exact: true });
        await expect(completed).toBeVisible();
        await expect(completed).toContainText(sandbox.name);
        await completed.getByRole('button', { name: 'Done', exact: true }).click();
        const remaining = 4 - index;
        if (remaining) await expect(notice).toContainText(`Deleting ${remaining} environment`);
      }
      await expect(notice).toHaveCount(0);
      await page.goto('/agents/agt_contract');
      await expect(composer).toBeEnabled();
      await expect(composer).toBeInViewport();
      expect(fixture.writes).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}

for (const restored of [false, true]) {
  test(`LOCAL deletion completes after a 100ms reopen without reload, restored=${restored}`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    boundary.agent = { ...boundary.agent, status: 'stopped' };
    boundary.workspace = {
      ...boundary.workspace,
      agents: [{ ...boundary.workspace.agents[0]!, status: 'stopped' }],
    };
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await boundary.route(page, baseURL!);
    const other = {
      action: { kind: 'delete_agent', agentId: 'agt_other' },
      key: 'synthetic-other-deletion',
      accepted: true,
    };
    const uncertain = {
      action: { kind: 'delete_agent', agentId: boundary.agent.id },
      key: 'synthetic-uncertain-deletion',
      accepted: false,
    };
    await page.addInitScript(
      (requests) => {
        for (const request of requests)
          localStorage.setItem(
            `cma:deletion-requests:local-owner:${request.key}`,
            JSON.stringify(request),
          );
      },
      restored ? [other, uncertain] : [other],
    );
    const agentPath = `/api/v1/agents/${boundary.agent.id}`;
    const deletes: { path: string; key?: string; body: string | null }[] = [];
    await page.route(`**${agentPath}`, (route) => {
      const request = route.request();
      if (request.method() !== 'DELETE') return route.fallback();
      deletes.push({
        path: new URL(request.url()).pathname,
        key: request.headers()['idempotency-key'],
        body: request.postData(),
      });
      return route.fulfill({ status: 202, body: '' });
    });
    const receipts = () =>
      page.evaluate(() =>
        Object.keys(localStorage)
          .filter((key) => key.startsWith('cma:deletion-requests:local-owner:'))
          .map((key) => JSON.parse(localStorage.getItem(key)!)),
      );
    // Freeze the clock only after the app and confirmation are ready.
    await page.clock.install();
    await page.goto(`/agents/${boundary.agent.id}`);
    const moreActions = page.getByRole('button', { name: 'More Agent actions', exact: true });
    let submit;
    if (restored) {
      submit = page.getByRole('button', { name: 'Check request', exact: true });
    } else {
      await moreActions.click();
      await page.getByRole('menuitem', { name: /^Delete task/ }).click();
      const confirmation = page.getByRole('dialog', { name: 'Delete Agent', exact: true });
      await confirmation.getByRole('checkbox').check();
      submit = confirmation.getByRole('button', { name: 'Delete Agent', exact: true });
    }
    await expect(submit).toBeEnabled();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 100);
    const anchor = await page.evaluate(() => Date.now());
    expect(deletes).toEqual([]);
    const [acceptance] = await Promise.all([
      page.waitForResponse(
        (response) =>
          response.request().method() === 'DELETE' &&
          new URL(response.url()).pathname === agentPath,
      ),
      submit.press('Enter'),
    ]);
    expect(acceptance.status()).toBe(202);
    const reopen = page
      .getByRole('list', { name: 'Current notifications', exact: true })
      .getByRole('button', { name: 'Deletion status', exact: true });
    await expect(reopen).toBeEnabled();
    const original = (await receipts()).find(
      (request) => request.action.agentId === boundary.agent.id,
    );
    expect(original).toEqual({
      ...uncertain,
      key: expect.any(String),
      accepted: true,
      acceptedAt: new Date(anchor).toISOString(),
    });
    expect(original.key).toBeTruthy();
    if (restored) expect(original.key).toBe(uncertain.key);
    await page.clock.runFor(100);
    await reopen.press('Enter');
    await page
      .getByRole('dialog', { name: 'Deletion progress' })
      .getByRole('button', { name: 'View deletion status for Agent 2' })
      .press('Enter');
    expect(await page.evaluate(() => Date.now())).toBe(anchor + 100);
    await expect(page.getByRole('dialog', { name: 'Deleting Agent', exact: true })).toBeVisible();
    boundary.agent = {
      ...boundary.agent,
      status: 'deleted',
      worktree: { ...boundary.agent.worktree, status: 'removed' },
    };
    boundary.workspace = { ...boundary.workspace, agents: [] };
    await expect
      .poll(async () => {
        await page.clock.runFor(250);
        return page.getByRole('dialog', { name: 'Agent deleted', exact: true }).isVisible();
      })
      .toBe(true);
    expect(await receipts()).toEqual([other]);
    expect(deletes).toEqual([{ path: agentPath, key: original.key, body: null }]);
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}

for (const theme of ['light', 'dark']) {
  for (const [width, zoom] of [
    [1280, 1],
    [390, 1],
    [1280, 2],
  ] as const) {
    test(`LOCAL deletion progress rows fit ${width}px at ${zoom * 100}% zoom in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      const writes: string[] = [];
      page.on('request', (request) => {
        if (
          new URL(request.url()).pathname.startsWith('/api/') &&
          !['GET', 'HEAD'].includes(request.method())
        )
          writes.push(`${request.method()} ${new URL(request.url()).pathname}`);
      });
      try {
        await page.setViewportSize({ width, height: 1000 });
        await fixture.route(page, baseURL!);
        await routeDeletions(page, fixture);
        await page.goto('/agents/agt_contract');
        await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
        await page.evaluate(
          ({ theme, zoom }) => {
            document.body.toggleAttribute('data-ds-dark-theme', theme === 'dark');
            document.documentElement.style.zoom = String(zoom);
            Object.defineProperty(navigator, 'clipboard', {
              configurable: true,
              value: {
                writeText: async (value: string) => {
                  sessionStorage.setItem('synthetic-copied-id', value);
                },
              },
            });
          },
          { theme, zoom },
        );
        await navigation(page, true);
        const sidebar = page.getByRole('complementary', {
          name: 'Application navigation',
          exact: true,
        });
        const summary = sidebar.getByText('Cleaning up 3 sandboxes', { exact: true });
        await summary.focus();
        await page.keyboard.press('Enter');
        const progress = sidebar.locator('details').filter({ hasText: 'Cleaning up 3 sandboxes' });
        for (const name of names) {
          const label = progress.getByText(name, { exact: true });
          await expect(label).toBeVisible();
          expect(
            await label.evaluate((element) => {
              const bounds = element.getBoundingClientRect();
              const range = document.createRange();
              range.selectNodeContents(element);
              const text = range.getBoundingClientRect();
              return text.top >= bounds.top - 1 && text.bottom <= bounds.bottom + 1;
            }),
          ).toBe(true);
        }
        const rows = progress.getByRole('listitem');
        await expect(rows).toHaveCount(3);
        const geometry = async () =>
          rows.evaluateAll((elements) =>
            elements.every((element, index) => {
              const row = element.getBoundingClientRect();
              const previous = elements[index - 1]?.getBoundingClientRect();
              const container = element.closest('details')!.getBoundingClientRect();
              return (
                element.scrollWidth <= element.clientWidth + 1 &&
                row.left >= container.left &&
                row.right <= container.right + 1 &&
                (previous === undefined || previous.bottom < row.top)
              );
            }),
          );
        expect(await geometry()).toBe(true);
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
        ).toBe(true);
        await expect(rows.nth(0)).toContainText('Deletion requested');
        await expect(rows.nth(1)).toContainText('Deleting');
        await expect(summary).toBeFocused();
        await page.keyboard.press('Tab');
        const view = rows.first().getByRole('button', { name: `View status for ${names[0]}` });
        await expect(view).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(summary).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(view).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(
          rows.first().getByRole('button', { name: `Copy support reference for ${names[0]}` }),
        ).toBeFocused();
        await page.keyboard.press('Enter');
        expect(await page.evaluate(() => sessionStorage.getItem('synthetic-copied-id'))).toBe(
          ids[0],
        );
        await expect(page.locator('[aria-label="Notifications"]')).toContainText(
          'Support reference copied.',
        );
        await page.evaluate(() =>
          Object.defineProperty(navigator, 'clipboard', {
            configurable: true,
            value: {
              writeText: async () => {
                throw new DOMException('Synthetic denial', 'NotAllowedError');
              },
            },
          }),
        );
        await rows
          .nth(1)
          .getByRole('button', { name: `Copy support reference for ${names[1]}` })
          .click();
        await expect(page.locator('[aria-label="Notifications"]')).toContainText(
          'Copy unavailable. Try again or contact support.',
        );
        await expect(rows.nth(1)).not.toContainText(ids[1]!);
        expect(await geometry()).toBe(true);
        await page.screenshot({ path: info.outputPath(`deletion-${width}-${zoom}-${theme}.png`) });
        await view.focus();
        await page.keyboard.press('Enter');
        await expect(
          page.getByRole('dialog', { name: 'Deleting Sandbox', exact: true }),
        ).toBeVisible();
        expect(writes).toEqual([]);
        expect(fixture.writes).toEqual([]);
        expect(fixture.boundary.writes).toEqual([]);
        expect(fixture.boundary.unexpected).toEqual([]);
        expect(fixture.boundary.errors).toEqual([]);
        expect(fixture.errors).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

registerDeletionStatusCases();

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL accepted Sandbox deletion stays dismissed at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalStartup();
      const sandbox = {
        ...fixture.sandbox,
        id: 'sbx_deletion_receipt',
        name: 'Research Sandbox',
        status: 'retiring',
        workspaces: [],
        workspace_count: 0,
        agent_count: 0,
        worktree_count: 0,
      };
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL!);
      await page.route(/\/api\/v1\/sandboxes(?:\?|$)/, (route) =>
        route.fulfill({ json: { items: [sandbox] } }),
      );
      await page.route(`**/api/v1/sandboxes/${sandbox.id}`, (route) =>
        route.fulfill({
          status: 404,
          json: { code: 'sandbox_not_found', detail: 'Sandbox not found.' },
        }),
      );
      await page.addInitScript(
        ({ sandboxId, theme }) => {
          localStorage.setItem('cma:appearance', theme);
          if (sessionStorage.getItem('deletion-seeded')) return;
          sessionStorage.setItem('deletion-seeded', 'yes');
          localStorage.setItem(
            'cma:deletion:local-owner',
            JSON.stringify({
              key: 'accepted-deletion',
              accepted: true,
              action: { kind: 'delete_sandbox', sandboxId },
            }),
          );
        },
        { sandboxId: sandbox.id, theme },
      );
      await page.goto('/');
      await navigation(page, true);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const summary = page.locator('summary[data-deletion-recovery]');
      await expect(summary).toHaveCount(1);
      await summary.press('Enter');
      const rows = page.getByRole('list', { name: 'Sandbox deletion progress' });
      await expect(rows.getByRole('listitem')).toHaveCount(1);
      const viewStatus = rows.getByRole('button', { name: 'View status for Research Sandbox' });
      await viewStatus.press('Enter');
      const status = page.getByRole('dialog', { name: 'Sandbox deletion status' });
      await expect(status.getByRole('status')).toHaveText(
        'Deletion was accepted. This Sandbox is no longer available to this account.',
      );
      await expect(status.getByRole('alert')).toHaveCount(0);
      await expect(status.getByRole('button', { name: 'Done' })).toHaveCount(0);
      const dismiss = status
        .locator('.modal__footer')
        .getByRole('button', { name: 'Dismiss', exact: true });
      await expect(dismiss).toBeInViewport({ ratio: 1 });
      await page.evaluate(() => document.fonts.ready);
      await page.screenshot({ path: info.outputPath(`deletion-dialog-${width}-${theme}.png`) });
      await status.locator('.modal__footer').getByRole('button', { name: 'Close' }).press('Enter');
      await expect(status).toHaveCount(0);
      await expect(summary).toHaveText('1 deletion needs checking');
      await expect(viewStatus).toBeFocused();
      await page.screenshot({ path: info.outputPath(`deletion-sidebar-${width}-${theme}.png`) });
      await viewStatus.press('Enter');
      await dismiss.press('Enter');
      await expect(status).toHaveCount(0);
      await expect(summary).toHaveCount(0);
      await page.reload();
      await navigation(page, true);
      await expect(summary).toHaveCount(0);
      expect(fixture.writes).toEqual([]);
    });
  }
}
