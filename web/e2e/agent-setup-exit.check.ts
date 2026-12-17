import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { choose } from './sandbox-status-filter.fixture';

for (const scenario of [
  {
    initial: 'stopping',
    final: 'stopped',
    before: 'Stopping',
    after: 'Agent stopped',
    filter: 'Stopped',
  },
  {
    initial: 'restarting',
    final: 'ready',
    before: 'Restarting',
    after: 'Ready',
    filter: 'Ready to start',
  },
  { initial: 'deleting', final: 'deleted', before: 'Deleting', after: 'Agent deleted' },
] as const) {
  test(`LOCAL Agent polling observes ${scenario.initial} to ${scenario.final} in place`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    const title = 'Lifecycle polling task';
    const updatedAt = boundary.agent.updated_at;
    const publish = (status: typeof scenario.initial | typeof scenario.final, at: string) => {
      boundary.agent = { ...boundary.agent, status, title, updated_at: at };
      boundary.workspace = {
        ...boundary.workspace,
        agents: boundary.workspace.agents.map((agent) =>
          agent.id === boundary.agent.id
            ? {
                ...agent,
                status,
                title,
                updated_at: at,
                task_status: status === 'ready' ? 'not_started' : undefined,
              }
            : agent,
        ),
      };
    };
    publish(scenario.initial, updatedAt);
    await page.clock.install();
    await boundary.route(page, baseURL!);
    const path = `/agents/${boundary.agent.id}`;
    const initialRead = boundary.waitForReadBody(page, new URL(`/api/v1${path}`, baseURL));
    await page.goto(path);
    expect(await initialRead).toMatchObject({ id: boundary.agent.id, status: scenario.initial });
    const toolbarStatus = page.locator('.agent-toolbar__status');
    await expect(toolbarStatus.getByText(scenario.before, { exact: true })).toBeVisible();
    const sandbox = toolbarStatus.getByRole('link', { name: 'Sandbox · Running', exact: true });
    await expect(sandbox).toHaveText('Sandbox · Running');
    await expect(sandbox).toHaveAttribute('data-sandbox-status', 'active');
    await expect(sandbox).toHaveAttribute('href', `/sandboxes/${boundary.sandbox.id}`);
    const taskRow = page
      .locator(`[data-node-id="agent:${boundary.agent.id}"]`)
      .filter({ visible: true });
    await expect(taskRow).toContainText(scenario.before);
    await expect(taskRow).toHaveAccessibleName(new RegExp(`${title}, ${scenario.before}`));
    await expect(page.getByRole('group', { name: 'Active', exact: true })).toContainText(title);
    const filterToggle = page.getByRole('button', { name: 'Filter', exact: true });
    if ((await filterToggle.getAttribute('aria-expanded')) !== 'true') await filterToggle.click();
    await choose(page, 'Agent status filter', 'Preparing');
    await expect(taskRow).toHaveCount(0);
    await choose(page, 'Agent status filter', scenario.before);
    await expect(taskRow).toBeVisible();
    const surface = page.locator('.agent-surface');
    const mounted = await surface.elementHandle();
    if (!mounted) throw new Error('Missing mounted Agent surface');

    const read = boundary.waitForReadBody(
      page,
      new URL(`/api/v1/workspaces/${boundary.workspace.id}`, baseURL),
    );
    publish(scenario.final, new Date(Date.parse(updatedAt) + 60_000).toISOString());
    await page.clock.runFor(15_100);
    expect(await read).toMatchObject({
      agents: expect.arrayContaining([
        expect.objectContaining({ id: boundary.agent.id, status: scenario.final }),
      ]),
    });
    await expect(toolbarStatus.getByText(scenario.after, { exact: true })).toBeVisible();
    await expect(taskRow).toHaveCount(0);
    if (scenario.filter !== undefined) {
      await choose(page, 'Agent status filter', scenario.filter);
      await expect(taskRow).toContainText(scenario.filter);
    } else {
      await choose(page, 'Agent status filter', 'All statuses');
      await expect(taskRow).toHaveCount(0);
    }
    expect(await surface.evaluate((node, original) => node === original, mounted)).toBe(true);
    await expect(page).toHaveURL(path);
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}

for (const scope of ['Shared', 'Synthetic research (Organization)']) {
  test(`LOCAL ${scope} Tasks filter uses the current Agent lifecycle`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    const statuses = ['deleting', 'restarting', 'stopping'] as const;
    const rows = statuses.map((status) => ({
      agent_id: `agt_scoped_${status}`,
      title: `Scoped ${status} task`,
      status,
      task_status: 'starting',
      created_at: boundary.agent.created_at,
      updated_at: boundary.agent.updated_at,
      creation_origin: 'manual',
    }));
    const mixed = [
      { ...rows[0]!, agent_id: 'agt_scoped_z_deleting' },
      {
        ...rows[0]!,
        agent_id: 'agt_scoped_z_starting',
        title: 'Preparing task',
        status: 'starting',
      },
      { ...rows[2]!, agent_id: 'agt_scoped_z_stopping' },
    ];
    const last = {
      ...mixed[1]!,
      agent_id: 'agt_scoped_zz_starting',
      title: 'Another preparing task',
    };
    const requests: URL[] = [];
    const titleReads: string[] = [];
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/organizations', (route) =>
      route.fulfill({
        json: { items: [{ id: 'research', display_name: 'Synthetic research', role: 'member' }] },
      }),
    );
    await page.route(
      (url) => url.pathname === '/api/v1/agents/provenance',
      (route) => {
        const url = new URL(route.request().url());
        requests.push(url);
        const status = url.searchParams.get('status');
        const taskStatus = url.searchParams.get('task_status');
        const cursor = url.searchParams.get('cursor');
        const preparing = taskStatus === 'starting';
        const candidates =
          cursor === rows[2]!.agent_id ? mixed : cursor === mixed[2]!.agent_id ? [last] : rows;
        return route.fulfill({
          json: {
            items: candidates.filter(
              (row) =>
                (status === null || row.status === status) &&
                (taskStatus === null || row.task_status === taskStatus),
            ),
            ...(preparing && candidates.length > 1 ? { next: candidates.at(-1)!.agent_id } : {}),
          },
        });
      },
    );
    await page.route(
      (url) => url.pathname.startsWith('/api/v1/agents/agt_scoped_'),
      (route) => {
        const id = new URL(route.request().url()).pathname.split('/').at(-1)!;
        titleReads.push(id);
        const row = [...rows, ...mixed, last].find((item) => item.agent_id === id);
        if (!row) throw new Error(`Unexpected scoped Agent read ${id}`);
        return route.fulfill({
          json: { ...row, id, title: `Current ${row.title}`, access: 'shared' },
        });
      },
    );
    await page.route('**/api/v1/resource-access/agent/agt_scoped_*', (route) =>
      route.fulfill({
        json: {
          owner: { kind: 'person', is_current_person: false },
          capabilities: ['view_details'],
          revalidate_at: null,
          policy_revision: 1,
        },
      }),
    );
    await page.goto('/agent-manager');
    const filterToggle = page.getByRole('button', { name: 'Filter', exact: true });
    if ((await filterToggle.getAttribute('aria-expanded')) !== 'true') await filterToggle.click();
    await choose(page, 'Navigation scope', scope);
    const tree = page.getByRole('tree', {
      name: scope === 'Shared' ? 'Shared Agents' : 'Organization Agents',
    });
    await expect(tree.getByRole('treeitem')).toHaveCount(3);

    for (const [status, label] of [
      ['deleting', 'Deleting'],
      ['restarting', 'Restarting'],
      ['stopping', 'Stopping'],
    ] as const) {
      await choose(page, 'Agent status filter', label);
      await expect(tree.getByRole('treeitem')).toHaveCount(1);
      await expect(tree.getByRole('treeitem')).toContainText(`Scoped ${status} task`);
      await expect(tree.locator('.tree-row__state')).toHaveText(label);
      await expect(tree.locator('.tree-row__state')).toHaveAttribute('data-tone', 'active');
      const query = requests.at(-1)!.searchParams;
      expect(query.get('status')).toBe(status);
      expect(query.has('task_status')).toBe(false);
      expect(query.get('shared')).toBe(scope === 'Shared' ? 'true' : 'false');
      expect(query.get('organization')).toBe(scope === 'Shared' ? null : 'research');
    }
    titleReads.length = 0;
    await choose(page, 'Agent status filter', 'Preparing');
    await expect(page.getByText('No matching tasks')).toBeVisible();
    expect(requests.at(-1)?.searchParams.get('task_status')).toBe('starting');
    expect(requests.at(-1)?.searchParams.has('status')).toBe(false);
    expect(titleReads).toEqual([]);

    const next = page.getByRole('button', { name: 'Next Agents', exact: true });
    await expect(next).toBeEnabled();
    await next.click();
    await expect(tree.getByRole('treeitem')).toHaveCount(1);
    await expect(tree.getByRole('treeitem')).toContainText('Current Preparing task');
    await expect(tree.locator('.tree-row__state')).toHaveText('Preparing');
    expect(titleReads).toEqual([mixed[1]!.agent_id]);
    expect(requests.at(-1)?.searchParams.get('cursor')).toBe(rows[2]!.agent_id);

    await expect(next).toBeEnabled();
    await next.click();
    await expect(tree.getByRole('treeitem')).toHaveCount(1);
    await expect(tree.getByRole('treeitem')).toContainText('Current Another preparing task');
    expect(titleReads).toEqual([mixed[1]!.agent_id, last.agent_id]);
    expect(requests.at(-1)?.searchParams.get('cursor')).toBe(mixed[2]!.agent_id);
    await expect(next).toBeDisabled();
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}

for (const scenario of [
  { status: 'provisioning', entry: 'panel', width: 1440, uncertain: true },
  { status: 'provisioning', entry: 'header', width: 390, uncertain: false },
  { status: 'provisioning', entry: 'list', width: 1440, uncertain: false },
  { status: 'provisioning', entry: 'header', width: 1440, uncertain: false, activeOnArrival: true },
] as const) {
  test(`LOCAL ${scenario.status} Agent exits through ${scenario.entry} at ${scenario.width}px`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    boundary.agent = {
      ...boundary.agent,
      status: 'starting',
      ready_at: undefined,
      title: 'Preparing Agent',
      sandbox: { ...boundary.agent.sandbox, status: scenario.status },
      ...(scenario.entry === 'panel'
        ? {
            first_message: {
              state: 'queued',
              purpose: 'task',
              queued_at: boundary.agent.created_at,
            },
          }
        : {}),
    };
    boundary.workspace = {
      ...boundary.workspace,
      agent_count: 2,
      worktree_count: 2,
      worktrees: [
        ...boundary.workspace.worktrees,
        { ...boundary.workspace.worktrees[0]!, id: 'wkt_sibling', agent_id: 'agt_sibling' },
      ],
      agents: [
        { ...boundary.workspace.agents[0]!, status: 'starting', title: 'Preparing Agent' },
        {
          ...boundary.workspace.agents[0]!,
          id: 'agt_sibling',
          worktree_id: 'wkt_sibling',
          status: 'starting',
          title: 'Sibling Agent',
        },
      ],
    };
    boundary.sandbox = {
      ...boundary.sandbox,
      status: scenario.status,
      agent_count: 2,
      worktree_count: 2,
      workspaces: [{ ...boundary.sandbox.workspaces[0]!, agent_count: 2, worktree_count: 2 }],
    };
    await page.setViewportSize({ width: scenario.width, height: 900 });
    await boundary.route(page, baseURL!);
    await page.route('**/api/v1/agents/agt_sibling', (route) => {
      if (route.request().method() !== 'GET') return route.fallback();
      return route.fulfill({
        json: {
          ...boundary.agent,
          id: 'agt_sibling',
          title: 'Sibling Agent',
          worktree: { ...boundary.agent.worktree, id: 'wkt_sibling' },
          sandbox: { ...boundary.agent.sandbox, status: boundary.sandbox.status },
        },
      });
    });
    await page.route('**/api/v1/agents/agt_sibling/skills', (route) =>
      route.request().method() === 'GET'
        ? route.fulfill({ json: { items: [], pending: false, can_install: true } })
        : route.fallback(),
    );
    await page.route('**/api/v1/agents/agt_sibling/channel-usage', (route) =>
      route.fulfill({
        json: {
          agent_id: 'agt_sibling',
          channel_usage: {
            active: false,
            has_history: false,
            first_used_at: null,
            last_used_at: null,
          },
        },
      }),
    );
    await page.route('**/api/v1/agents/agt_sibling/provenance', (route) =>
      route.fulfill({
        json: {
          agent_id: 'agt_sibling',
          created_at: boundary.agent.created_at,
          creation_origin: 'legacy_unknown',
        },
      }),
    );
    const writes: string[] = [];
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname;
      if (path.startsWith('/api/') && !['GET', 'HEAD'].includes(request.method()))
        writes.push(`${request.method()} ${path}`);
    });
    const deletes: { key?: string; body: string | null }[] = [];
    await page.route(`**/api/v1/sandboxes/${boundary.sandbox.id}`, (route) => {
      const request = route.request();
      if (
        request.method() === 'GET' &&
        'activeOnArrival' in scenario &&
        new URL(page.url()).pathname === `/sandboxes/${boundary.sandbox.id}` &&
        boundary.sandbox.status === 'provisioning'
      )
        boundary.sandbox = {
          ...boundary.sandbox,
          status: 'active',
          revision: boundary.sandbox.revision + 1,
        };
      if (request.method() !== 'DELETE') return route.fallback();
      deletes.push({ key: request.headers()['idempotency-key'], body: request.postData() });
      if (scenario.uncertain && deletes.length === 1)
        return route.fulfill({
          status: 503,
          json: { code: 'unavailable', detail: 'Delete response unavailable.' },
        });
      boundary.sandbox = { ...boundary.sandbox, status: 'retiring' };
      return route.fulfill({ status: 202, json: boundary.sandbox });
    });
    await page.goto(`/agents/${boundary.agent.id}`);
    const preparation = page.getByRole('region', { name: 'Task preparation' });
    await expect(page.getByText(/removes the environment and all Agents/)).toHaveCount(0);
    if (scenario.entry === 'panel') {
      const cancellation = preparation.getByRole('button', {
        name: 'View cancellation options',
        exact: true,
      });
      await expect(preparation.getByText('Setup details', { exact: true })).toBeVisible();
      await expect(cancellation).toHaveCount(0);
      await preparation.getByText('Setup details', { exact: true }).click();
      await cancellation.click();
    } else {
      if (scenario.entry === 'header') {
        await page.getByRole('button', { name: 'More Agent actions', exact: true }).click();
        await expect(page.getByRole('menuitem', { name: /^Stop agent/ })).toHaveAttribute(
          'aria-disabled',
          'true',
        );
        await expect(page.getByRole('menuitem', { name: /^Delete task/ })).toHaveAttribute(
          'aria-disabled',
          'true',
        );
      } else {
        await expect(page.getByRole('treeitem', { name: /Sibling Agent/ })).toBeVisible();
        await page.getByRole('button', { name: 'Options for Preparing Agent' }).click();
      }
      const review = page.getByRole('menuitem', { name: /^Review environment/ });
      await expect(review).toHaveAccessibleName('Review environment');
      await review.click();
    }
    await expect(page).toHaveURL(`/sandboxes/${boundary.sandbox.id}`);
    expect(writes).toEqual([]);
    const more = page.getByRole('button', { name: 'More actions', exact: true });
    await more.click();
    await page.getByRole('menuitem', { name: /^Delete Sandbox/ }).click();
    const confirmation = page.getByRole('dialog', { name: 'Delete Sandbox', exact: true });
    await expect(confirmation).toContainText(
      'This deletes the whole Sandbox environment, including all Agents, Workspaces, and files inside it.',
    );
    if ('activeOnArrival' in scenario) {
      expect(boundary.sandbox.status).toBe('active');
      await expect(confirmation).not.toContainText('cancel setup');
    }
    expect(writes).toEqual([]);
    await expect(
      confirmation.getByRole('button', { name: 'Request deletion', exact: true }),
    ).toBeDisabled();
    await confirmation.getByRole('button', { name: 'Keep environment', exact: true }).click();
    await expect(confirmation).toHaveCount(0);
    expect(writes).toEqual([]);
    await more.click();
    await page.getByRole('menuitem', { name: /^Delete Sandbox/ }).click();
    await expect(confirmation.getByRole('checkbox')).not.toBeChecked();
    await expect(
      confirmation.getByRole('button', { name: 'Request deletion', exact: true }),
    ).toBeDisabled();
    await confirmation.getByRole('checkbox').check();
    await confirmation.getByRole('button', { name: 'Request deletion', exact: true }).dblclick();
    if (scenario.uncertain) {
      await expect(page.getByRole('dialog', { name: 'Deleting Sandbox' })).toContainText(
        'not been confirmed',
      );
      await expect(
        page.getByRole('alert').filter({
          hasText: 'The request could not be confirmed. Check its current status.',
        }),
      ).toBeVisible();
      expect(deletes).toHaveLength(1);
      await page.reload();
      const retry = page.getByRole('button', { name: 'Check request', exact: true });
      await expect(retry).toBeEnabled();
      await expect(page.getByRole('dialog', { name: 'Sandbox deleted', exact: true })).toHaveCount(
        0,
      );
      expect(deletes).toHaveLength(1);
      await retry.click();
    }
    await expect(
      page.getByRole('list', { name: 'Current notifications' }).getByText('Deleting 1 environment'),
    ).toBeVisible();
    expect(deletes).toHaveLength(scenario.uncertain ? 2 : 1);
    expect(deletes[0]!.key).toBeTruthy();
    if (scenario.uncertain) expect(deletes[1]).toEqual(deletes[0]);
    const detailFirst = scenario.entry === 'panel';
    if (detailFirst) await page.clock.install();
    // Reload from Agent Manager so the Sandbox page's detail refresh cannot settle the receipt
    // before the reopened status dialog observes retirement.
    await page.goto('/agent-manager');
    await page.reload();
    await page
      .getByRole('list', { name: 'Current notifications' })
      .getByRole('button', { name: 'Deletion status', exact: true })
      .click();
    const reopen = page.getByRole('button', { name: /View deletion status for Sandbox/ });
    await expect(reopen).toBeEnabled();
    if (detailFirst) await page.clock.pauseAt(new Date(Date.now() + 500));
    await reopen.press('Enter');
    const progress = page.getByRole('dialog', { name: 'Deleting Sandbox', exact: true });
    await expect(progress).toContainText(
      'Check Environments for your current Sandbox capacity while deletion finishes.',
    );
    await expect(progress.getByText('Last status read:')).toBeVisible();
    expect(deletes).toHaveLength(scenario.uncertain ? 2 : 1);
    await expect(page.getByRole('dialog', { name: 'Sandbox deleted', exact: true })).toHaveCount(0);
    boundary.sandbox = { ...boundary.sandbox, status: 'retired' };
    if (detailFirst) {
      // Keep the dialog's poll paused while the original detail page reads terminal state.
      const detail = page.waitForResponse(
        (response) =>
          new URL(response.url()).pathname === `/api/v1/sandboxes/${boundary.sandbox.id}` &&
          response.request().method() === 'GET' &&
          response.ok(),
      );
      await page.evaluate((path) => {
        window.dispatchEvent(new CustomEvent('cma:route-request', { detail: path }));
      }, `/sandboxes/${boundary.sandbox.id}`);
      expect(await (await detail).json()).toMatchObject({
        id: boundary.sandbox.id,
        status: 'retired',
      });
      await expect(page.locator('.deletion-notice')).toHaveCount(0);
      await page.clock.resume();
    }
    await expect(page.getByRole('dialog', { name: 'Sandbox deleted', exact: true })).toBeVisible();
    expect(writes).toEqual(
      Array(scenario.uncertain ? 2 : 1).fill(`DELETE /api/v1/sandboxes/${boundary.sandbox.id}`),
    );
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
