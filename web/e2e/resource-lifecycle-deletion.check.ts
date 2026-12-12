import { registerDeletionConfirmationCases } from './redesign-deletion.cases';
import { test, expect, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import {
  environments,
  expand,
  expandIdleSandboxes,
  insideViewport,
  navigation,
  noEffects,
  resourceRow,
  routeOtherWorkspace,
} from './resource-lifecycle.fixture';

async function pauseFixture(page: Page, origin: string) {
  const boundary = new LocalStartup();
  boundary.agent = { ...boundary.agent, status: 'working' };
  boundary.workspace = {
    ...boundary.workspace,
    agents: boundary.workspace.agents.map((agent) => ({ ...agent, status: 'working' })),
  };
  const path = `/api/v1/sandboxes/${boundary.sandbox.id}`;
  const pauseId = 'pause-fixture';
  const pausing: NonNullable<typeof boundary.sandbox.lifecycle> = {
    pause: { allowed: false, reason: 'not_active' },
    revive: { allowed: false, reason: 'not_paused' },
    operation: { op_id: pauseId, op_kind: 'pause_sandbox', phase: 'executing' },
    result: {
      state: 'in_progress',
      operation_id: pauseId,
      started_at: localTime,
      result_due_at: '2026-09-05T00:01:30Z',
      continuing: true,
      actions: ['observe'],
    },
  };
  const pauseKeys: string[] = [];
  await boundary.route(page, origin);
  await page.route(`**${path}/pause`, (route) => {
    expect(route.request().method()).toBe('POST');
    const key = route.request().headers()['idempotency-key'];
    expect(key).toBeTruthy();
    pauseKeys.push(key!);
    boundary.sandbox = { ...boundary.sandbox, status: 'pausing', lifecycle: pausing, revision: 2 };
    return route.fulfill({ status: 202, json: boundary.sandbox });
  });
  return { boundary, path, pausing, pauseKeys };
}

test('LOCAL Pause settles after a working Agent becomes quiet', async ({ page, baseURL }) => {
  const { boundary, pauseKeys } = await pauseFixture(page, baseURL!);
  await page.goto(`/sandboxes/${boundary.sandbox.id}`);
  await page.getByRole('button', { name: 'Pause', exact: true }).click();
  await expect(
    page
      .getByRole('list', { name: 'Current notifications' })
      .getByText('Pause request accepted.', { exact: true }),
  ).toBeVisible();
  await expect(page.getByText('Pause reached its wait limit', { exact: true })).toHaveCount(0);
  boundary.agent = { ...boundary.agent, status: 'paused' };
  boundary.sandbox = {
    ...boundary.sandbox,
    status: 'paused',
    revision: 3,
    lifecycle: { pause: { allowed: false, reason: 'not_active' }, revive: { allowed: true } },
  };
  await expect(
    page
      .getByRole('list', { name: 'Current notifications' })
      .getByText('Sandbox paused.', { exact: true }),
  ).toBeVisible();
  await expect(page.getByRole('button', { name: 'Resume', exact: true })).toBeEnabled();
  expect(pauseKeys).toHaveLength(1);
  noEffects(boundary);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Pause timeout allows advertised retirement at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { boundary, path, pausing, pauseKeys } = await pauseFixture(page, baseURL!);
      const deleteKeys: string[] = [];
      await page.route(`**${path}`, (route) => {
        if (route.request().method() !== 'DELETE') return route.fallback();
        const key = route.request().headers()['idempotency-key'];
        expect(key).toBeTruthy();
        expect(boundary.agent.status).toBe('working');
        deleteKeys.push(key!);
        boundary.sandbox = {
          ...boundary.sandbox,
          status: 'retiring',
          lifecycle: { pause: { allowed: false }, revive: { allowed: false } },
          revision: 5,
        };
        return route.fulfill({ status: 202, json: boundary.sandbox });
      });
      await page.goto(`/sandboxes/${boundary.sandbox.id}`);
      await page.getByRole('button', { name: 'Pause', exact: true }).click();
      await expect(
        page
          .getByRole('list', { name: 'Current notifications' })
          .getByText('Pause request accepted.', { exact: true }),
      ).toBeVisible();
      const timedOut = {
        ...pausing.result!,
        state: 'recoverable_pending' as const,
        code: 'lifecycle_wait_exceeded',
      };
      boundary.sandbox = {
        ...boundary.sandbox,
        lifecycle: { ...pausing, result: timedOut },
        revision: 3,
      };
      await page.reload();
      const timeout = page.getByRole('alert').filter({ hasText: 'Pause reached its wait limit' });
      await expect(timeout).toContainText('The pause is still running in the background.');
      await expect(timeout.getByRole('button', { name: 'View progress' })).toBeEnabled();
      await insideViewport(timeout);
      await page.screenshot({ path: info.outputPath(`pause-timeout-${width}-${theme}.png`) });
      const menu = page.getByRole('button', { name: 'More actions' });
      const remove = page.getByRole('menuitem', { name: /^Delete Sandbox/ });
      await menu.click();
      await expect(remove).toBeDisabled();
      await expect(remove).toContainText('View progress');
      await page.keyboard.press('Escape');
      boundary.sandbox = {
        ...boundary.sandbox,
        lifecycle: { ...pausing, result: { ...timedOut, actions: ['observe', 'retire'] } },
        revision: 4,
      };
      await menu.click();
      await expect(remove).toBeEnabled();
      await page.screenshot({ path: info.outputPath(`delete-action-${width}-${theme}.png`) });
      await remove.click();
      const confirm = page.getByRole('dialog', { name: 'Delete Sandbox', exact: true });
      await confirm.getByRole('checkbox').check();
      await confirm.getByRole('button', { name: 'Request deletion', exact: true }).click();
      await page.getByRole('button', { name: 'View status', exact: true }).click();
      await page
        .getByRole('button', { name: 'View Sandbox deletion status (1)', exact: true })
        .click();
      const progress = page.getByRole('dialog', { name: 'Deleting Sandbox', exact: true });
      await expect(progress).toBeVisible();
      await expect(progress).toContainText('Delete request accepted');
      await insideViewport(progress);
      await page.screenshot({ path: info.outputPath(`retirement-${width}-${theme}.png`) });
      boundary.agent = { ...boundary.agent, status: 'stopped' };
      boundary.sandbox = { ...boundary.sandbox, status: 'retired', revision: 6 };
      await expect(
        page.getByRole('dialog', { name: 'Sandbox deleted', exact: true }),
      ).toBeVisible();
      expect(pauseKeys).toHaveLength(1);
      expect(deleteKeys).toHaveLength(1);
      noEffects(boundary);
    });
  }
}

for (const width of [1440, 390]) {
  for (const kind of ['Sandbox', 'Workspace', 'Agent'] as const) {
    test(`LOCAL ${kind} deletion preserves its key through reload and keeps its sibling at ${width}px`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 900 });
      const boundary = new LocalStartup();
      boundary.agent = { ...boundary.agent, status: 'stopped' };
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.map((agent) => ({ ...agent, status: 'stopped' })),
      };
      boundary.sandbox = {
        ...boundary.sandbox,
        lifecycle: { pause: { allowed: true }, revive: { allowed: false, reason: 'not_paused' } },
      };
      const siblingSandbox = {
        ...boundary.sandbox,
        id: 'sbx_sibling',
        name: 'Sibling Sandbox',
        workspaces: [],
      };
      const siblingWorkspace = {
        ...boundary.workspace,
        id: 'wks_sibling',
        name: 'Sibling Workspace',
        agents: [],
        worktrees: [],
        agent_count: 0,
        worktree_count: 0,
      };
      const siblingAgent = {
        ...boundary.workspace.agents[0]!,
        id: 'agt_sibling',
        worktree_id: 'wkt_sibling',
        title: 'Sibling Agent',
      };
      if (kind === 'Agent')
        boundary.workspace = {
          ...boundary.workspace,
          agents: [...boundary.workspace.agents, siblingAgent],
        };
      boundary.sandbox = {
        ...boundary.sandbox,
        workspaces: [boundary.workspace, ...(kind === 'Workspace' ? [siblingWorkspace] : [])],
      };
      await boundary.route(page, baseURL!);
      if (kind === 'Sandbox')
        await page.route(
          (url) => url.origin === baseURL && url.pathname === '/api/v1/sandboxes',
          (route) => {
            expect(route.request().method()).toBe('GET');
            return route.fulfill({ json: { items: [boundary.sandbox, siblingSandbox] } });
          },
        );
      const siblingReads: Record<string, () => unknown> = {
        '/api/v1/sandboxes/sbx_sibling': () => siblingSandbox,
        '/api/v1/sandboxes/sbx_sibling/workspaces': () => ({ items: [] }),
        '/api/v1/workspaces/wks_sibling': () => siblingWorkspace,
        '/api/v1/workspaces/wks_sibling/worktrees': () => ({ items: [] }),
        '/api/v1/agents/agt_sibling': () => ({
          ...boundary.agent,
          id: siblingAgent.id,
          title: siblingAgent.title,
          status: siblingAgent.status,
          worktree: {
            ...boundary.agent.worktree,
            id: siblingAgent.worktree_id,
            agent_id: siblingAgent.id,
            status: 'ready',
          },
        }),
        '/api/v1/agents/agt_sibling/channel-usage': () => ({
          agent_id: siblingAgent.id,
          channel_usage: {
            active: false,
            has_history: false,
            first_used_at: null,
            last_used_at: null,
          },
        }),
        '/api/v1/agents/agt_sibling/provenance': () => ({
          agent_id: siblingAgent.id,
          created_at: boundary.agent.created_at,
          creation_origin: 'legacy_unknown',
        }),
        '/api/v1/agents/agt_sibling/transcript': () => ({
          agent_id: siblingAgent.id,
          through_seq: 0,
          turns: [],
        }),
        '/api/v1/agents/agt_sibling/usage': () => ({
          agent_id: siblingAgent.id,
          through_seq: 0,
          input_tokens: 0,
          output_tokens: 0,
          context_used: 0,
        }),
      };
      for (const [path, body] of Object.entries(siblingReads))
        await page.route(`**${path}`, (route) => {
          expect(route.request().method()).toBe('GET');
          return route.fulfill({ json: body() });
        });
      const id =
        kind === 'Sandbox'
          ? boundary.sandbox.id
          : kind === 'Workspace'
            ? boundary.workspace.id
            : boundary.agent.id;
      const siblingId =
        kind === 'Sandbox'
          ? siblingSandbox.id
          : kind === 'Workspace'
            ? siblingWorkspace.id
            : siblingAgent.id;
      const collection =
        kind === 'Sandbox' ? 'sandboxes' : kind === 'Workspace' ? 'workspaces' : 'agents';
      const path = `/api/v1/${collection}/${id}`;
      const deletes: string[] = [];
      await page.route(`**${path}`, async (route) => {
        if (route.request().method() !== 'DELETE') return route.fallback();
        const key = route.request().headers()['idempotency-key'];
        expect(key).toBeTruthy();
        deletes.push(key!);
        if (kind === 'Sandbox') boundary.sandbox = { ...boundary.sandbox, status: 'retiring' };
        if (kind === 'Workspace')
          boundary.workspace = { ...boundary.workspace, status: 'removing' };
        return kind === 'Agent'
          ? route.fulfill({ status: 202, body: '' })
          : route.fulfill({
              status: 202,
              json: kind === 'Sandbox' ? boundary.sandbox : boundary.workspace,
            });
      });
      await page.goto('/agent-manager');
      await environments(page);
      if (kind === 'Sandbox') await expandIdleSandboxes(page);
      else await expand(resourceRow(page, 'sandbox', boundary.sandbox.id));
      const target = resourceRow(page, kind.toLowerCase(), id);
      const sibling = resourceRow(page, kind.toLowerCase(), siblingId);
      await expect(sibling).toBeVisible();
      await target.hover();
      await target.getByRole('button', { name: /^Options for / }).click();
      await page
        .getByRole('menuitem', { name: kind === 'Workspace' ? 'Remove' : 'Delete', exact: true })
        .click();
      const confirm = page.getByRole('dialog', { name: `Delete ${kind}`, exact: true });
      await expect(confirm).toBeVisible();
      expect(deletes).toEqual([]);
      await confirm.getByRole('checkbox').check();
      await confirm
        .getByRole('button', {
          name: kind === 'Sandbox' ? 'Request deletion' : `Delete ${kind}`,
          exact: true,
        })
        .click();
      await expect(
        page
          .getByRole('list', { name: 'Current notifications' })
          .getByText(`Deleting 1 ${kind === 'Sandbox' ? 'environment' : kind}`, {
            exact: true,
          }),
      ).toBeVisible();
      await expect(confirm).toHaveCount(0);
      await expect(page.getByRole('dialog', { name: `${kind} deleted`, exact: true })).toHaveCount(
        0,
      );
      expect(deletes).toHaveLength(1);
      const stored = () =>
        page.evaluate(
          () =>
            JSON.parse(localStorage.getItem('cma:deletion:local-owner') ?? 'null') as {
              key: string;
              accepted: boolean;
            } | null,
        );
      await expect.poll(stored).toMatchObject({ key: deletes[0], accepted: true });
      await navigation(page, false);
      await page
        .getByRole('list', { name: 'Current notifications', exact: true })
        .getByRole('button', { name: 'View status', exact: true })
        .click();
      await page
        .getByRole('button', { name: `View ${kind} deletion status (1)`, exact: true })
        .click();
      const progress = page.getByRole('dialog', { name: `Deleting ${kind}`, exact: true });
      await expect(progress).toBeVisible();
      await expect(progress).toContainText('Delete request accepted');
      await expect(page.locator('.react-aria-ModalOverlay').filter({ has: progress })).toHaveCSS(
        'opacity',
        '1',
      );
      for (const dark of [false, true]) {
        await page.evaluate(
          (value) => document.body.toggleAttribute('data-ds-dark-theme', value),
          dark,
        );
        await insideViewport(progress);
        await page.screenshot({
          path: info.outputPath(`${kind}-${width}-${dark ? 'dark' : 'light'}-deleting.png`),
          fullPage: true,
        });
      }
      await page.reload();
      await expect(page.getByRole('dialog')).toHaveCount(0);
      await expect.poll(stored).toMatchObject({ key: deletes[0], accepted: true });
      await navigation(page, false);
      await page
        .getByRole('list', { name: 'Current notifications' })
        .getByRole('button', { name: 'View status', exact: true })
        .click();
      await page
        .getByRole('button', { name: `View ${kind} deletion status (1)`, exact: true })
        .click();
      await expect(progress).toBeVisible();
      expect(deletes).toHaveLength(1);
      if (kind === 'Sandbox') boundary.sandbox = { ...boundary.sandbox, status: 'retired' };
      if (kind === 'Workspace') {
        // Two ready directories keep the sibling's Workspace row visible after removal.
        const otherWorkspace = await routeOtherWorkspace(page, siblingWorkspace);
        boundary.workspace = { ...boundary.workspace, status: 'removed' };
        boundary.sandbox = {
          ...boundary.sandbox,
          workspaces: [boundary.workspace, siblingWorkspace, otherWorkspace],
        };
      }
      if (kind === 'Agent') {
        boundary.agent = {
          ...boundary.agent,
          status: 'deleted',
          worktree: { ...boundary.agent.worktree, status: 'removed' },
        };
        boundary.workspace = { ...boundary.workspace, agents: [siblingAgent] };
      }
      const complete = page.getByRole('dialog', { name: `${kind} deleted`, exact: true });
      await expect(complete).toBeVisible({ timeout: 10000 });
      await complete.getByRole('button', { name: 'Done', exact: true }).click();
      await page.reload();
      await environments(page);
      if (kind === 'Workspace') await expandIdleSandboxes(page);
      if (kind !== 'Sandbox') await expand(resourceRow(page, 'sandbox', boundary.sandbox.id));
      await expect(target).toHaveCount(0);
      await expect(sibling).toBeVisible();
      expect(deletes).toHaveLength(1);
      noEffects(boundary);
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL a stopped Sandbox cleanup stays checkable from the deletion queue at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      const boundary = new LocalStartup();
      boundary.sandbox = {
        ...boundary.sandbox,
        status: 'retiring',
        lifecycle: {
          pause: { allowed: false },
          revive: { allowed: false },
          result: {
            state: 'failed',
            code: 'retirement_retry_exhausted',
            continuing: false,
            actions: ['observe'],
          },
        },
      };
      const request = {
        action: { kind: 'delete_sandbox', sandboxId: boundary.sandbox.id },
        key: 'sandbox-cleanup-request',
        accepted: true,
      };
      await page.addInitScript(
        ({ request, theme }) => {
          localStorage.setItem('cma:appearance', theme);
          localStorage.setItem('cma:deletion:local-owner', JSON.stringify(request));
        },
        { request, theme },
      );
      await boundary.route(page, baseURL!);
      await page.goto('/agent-manager');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const launcher = page
        .getByRole('list', { name: 'Current notifications' })
        .getByRole('button', { name: 'View status', exact: true });
      await launcher.focus();
      for (const attempt of [1, 2, 3]) {
        await page.keyboard.press('Enter');
        const queue = page.getByRole('dialog', { name: 'Deletion progress' });
        const row = queue.getByRole('listitem');
        await expect(row, `queue visit ${attempt}`).toContainText(
          attempt === 1
            ? 'Sandbox delete request accepted. Open the receipt to check the current cleanup status.'
            : 'Sandbox deletion stopped.',
        );
        await insideViewport(queue);
        await row.getByRole('button', { name: 'View Sandbox deletion status (1)' }).press('Enter');
        const receipt = page.getByRole('dialog', { name: 'Sandbox deletion stopped' });
        await expect(receipt.getByRole('status')).toContainText(
          'Automatic cleanup stopped after repeated failures. Contact support with this request reference.',
        );
        const reference = receipt.getByText(request.key, { exact: true });
        await expect(reference).toBeHidden();
        await receipt.getByText('Technical details', { exact: true }).press('Enter');
        await expect(reference).toBeVisible();
        await expect(receipt.getByText(/while deletion finishes/)).toHaveCount(0);
        if (attempt === 3) {
          boundary.sandbox = { ...boundary.sandbox, status: 'retired', lifecycle: undefined };
          await receipt.getByRole('button', { name: 'Refresh status' }).press('Enter');
          const complete = page.getByRole('dialog', { name: 'Sandbox deleted' });
          await expect(complete.getByRole('status')).toHaveText('Sandbox deletion is confirmed.');
          await expect(complete.locator(':focus')).toHaveCount(1);
          await complete.getByRole('button', { name: 'Done' }).press('Enter');
          await expect(launcher).toHaveCount(0);
          await expect(page.locator('#agent-manager-main')).toBeFocused();
          break;
        }
        await receipt.getByText('Close', { exact: true }).press('Enter');
        await expect(
          width === 390 ? launcher : page.getByRole('button', { name: 'View deletion receipts' }),
        ).toBeFocused();
      }
      noEffects(boundary);
    });
  }
}

registerDeletionConfirmationCases();
