import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

for (const kind of ['workspace', 'agent'] as const) {
  test(`LOCAL withdraws the cached ${kind} name when its point read refuses access`, async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(30_000);
    const fixture = new LocalStartup();
    await fixture.route(page, baseURL!);
    const sandbox = {
      access: 'shared',
      id: 'sbx_refusal',
      name: 'Refusal fixture environment',
      status: 'active',
      created_at: localTime,
      updated_at: localTime,
      last_activity_at: localTime,
      workspace_count: 2,
      worktree_count: 1,
      agent_count: 1,
    };
    const workspace = {
      access: 'shared',
      id: 'wks_refusal',
      sandbox_id: sandbox.id,
      name: 'Revocable review directory',
      status: 'ready',
      created_at: localTime,
      worktree_count: 1,
      agent_count: 1,
    };
    const sibling = {
      ...workspace,
      id: 'wks_sibling',
      name: 'Sibling research directory',
      worktree_count: 0,
      agent_count: 0,
    };
    const worktree = {
      access: 'shared',
      id: 'wt_refusal',
      sandbox_id: sandbox.id,
      workspace_id: workspace.id,
      name: 'Review branch',
      status: 'ready',
      agent_id: 'agt_refusal',
    };
    const agent = {
      id: worktree.agent_id,
      worktree_id: worktree.id,
      sandbox_id: sandbox.id,
      workspace_id: workspace.id,
      title: 'Revocable review conversation',
      status: 'ready',
      updated_at: localTime,
    };
    const target = kind === 'workspace' ? workspace : agent;
    const title = kind === 'workspace' ? workspace.name : agent.title;
    const api = '/api/v1';
    const detailPath = `${api}/${kind === 'workspace' ? 'workspaces' : 'agents'}/${target.id}`;
    const authorityPath = `${api}/resource-access/${kind}/${target.id}`;
    let revoked = false;
    const writes: string[] = [];
    let pointDenials = 0;
    await page.route('**/api/v1/**', async (route) => {
      const url = new URL(route.request().url());
      const path = url.pathname;
      const reply = (json: unknown, status = 200) => route.fulfill({ json, status });
      if (route.request().method() !== 'GET') writes.push(path);
      if (revoked && (path === authorityPath || path === detailPath)) {
        pointDenials++;
        return reply({ code: 'resource_not_found', detail: 'Access was removed.' }, 404);
      }
      if (path === `${api}/organizations`)
        return reply({ items: [{ id: 'org_refusal', display_name: 'Research', role: 'viewer' }] });
      if (path === `${api}/sandboxes` && url.searchParams.has('organization'))
        return reply({ items: [sandbox] });
      if (path === `${api}/sandboxes/${sandbox.id}`)
        return reply({ ...sandbox, workspaces: [workspace, sibling] });
      if (path === `${api}/workspaces/${workspace.id}`)
        return reply({ ...workspace, worktrees: [worktree], agents: [agent] });
      if (path === `${api}/workspaces/${sibling.id}`)
        return reply({ ...sibling, worktrees: [], agents: [] });
      if (path === `${api}/agents/${agent.id}`)
        return reply({ ...agent, access: 'shared', created_at: localTime });
      if (path === `${api}/agents/${agent.id}/provenance`)
        return reply({ agent_id: agent.id, created_at: localTime, creation_origin: 'manual' });
      if (path === `${api}/agents/${agent.id}/transcript`)
        return reply({ agent_id: agent.id, through_seq: 0, turns: [] });
      if (path === `${api}/agents/${agent.id}/events`) return reply({ items: [] });
      if (path === `${api}/agents/${agent.id}/channel-usage`)
        return reply({
          agent_id: agent.id,
          channel_usage: {
            active: false,
            has_history: false,
            first_used_at: null,
            last_used_at: null,
          },
        });
      if (
        [sandbox.id, workspace.id, sibling.id, agent.id].some((id) => path.endsWith(`/${id}`)) &&
        path.startsWith(`${api}/resource-access/`)
      )
        return reply({
          owner: { kind: 'organization', organization_id: 'org_refusal' },
          capabilities: ['view_details', 'view_history'],
          revalidate_at: new Date(Date.now() + 50_000).toISOString(),
          policy_revision: 1,
        });
      return route.fallback();
    });
    const incarnation = 'a'.repeat(64);
    await page.route(`**/api/v2/agents/${agent.id}/events/head`, (route) =>
      route.fulfill({
        json: {
          object: 'cma.agent.event_head',
          schema_version: 1,
          agent_id: agent.id,
          incarnation,
          through_cursor: `ag1.${incarnation}.0`,
          active_turn: null,
        },
      }),
    );
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.goto(`/sandboxes/${sandbox.id}`);
    const navigation = page.getByRole('complementary', { name: 'Application navigation' });
    await navigation.getByRole('button', { name: 'Environments', exact: true }).click();
    await navigation.getByRole('button', { name: /^Filter/ }).click();
    await navigation.getByRole('button', { name: 'Navigation scope', exact: true }).click();
    await page.getByRole('option', { name: 'Research (Organization)', exact: true }).click();
    const tree = navigation.getByRole('tree').filter({
      has: page.getByRole('link', { name: new RegExp(sandbox.name) }),
    });
    await expect(tree).toBeVisible();
    const expand = tree.getByRole('button', { name: `Expand ${sandbox.name}` });
    if (await expand.isVisible()) await expand.click();
    await expect(tree.locator(`a[href="/workspaces/${workspace.id}"]`)).toBeVisible();
    if (kind === 'agent') {
      const open = tree.getByRole('button', { name: `Expand ${workspace.name}` });
      if (await open.isVisible()) await open.click();
    }
    await tree.locator(`a[href="${detailPath.slice(api.length)}"]`).click();
    await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible();
    await expect(page.locator('[data-route-announcement]')).toContainText(title);
    const collapse = tree.getByRole('button', { name: `Collapse ${workspace.name}` });
    if (await collapse.isVisible()) await collapse.click();
    revoked = true;
    if (kind === 'workspace')
      await page.getByRole('button', { name: 'Refresh Workspace access' }).click();
    else await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await expect.poll(() => pointDenials).toBeGreaterThan(0);
    await expect(page.getByRole('heading', { name: title, exact: true })).toHaveCount(0);
    await expect(page.locator('[data-route-announcement]')).not.toContainText(title);
    await expect(page).not.toHaveTitle(new RegExp(title));
    await expect
      .poll(() =>
        page.locator('body').evaluate((body, name) => body.innerHTML.includes(name), title),
      )
      .toBe(false);
    await expect(tree.getByRole('link', { name: new RegExp(sibling.name) })).toBeVisible();
    expect(writes).toEqual([]);
  });
}
