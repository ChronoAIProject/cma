import { expect, type Page } from '@playwright/test';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { axStatusTexts, chromiumAXTree } from './operations-activity-sandbox-a11y.fixture';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageFilterOptions } from './usage-filter-options.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { metricRow } from '../src/usage/metrics/fixtures.test-support';
import type { AdminSandboxDetail } from '@cma/client';
import { openSkills, problem, skill, SkillCatalogFixture } from './skill-catalog.fixture';

async function expectPoliteStatus(page: Page, text: string) {
  expect(axStatusTexts(await chromiumAXTree(page))).toContainEqual({
    live: 'polite',
    atomic: true,
    text,
  });
}

test('Operations shows consistent failure categories and keeps refresh focus', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  const now = '2026-10-20T16:30:00Z';
  const sandbox: AdminSandboxDetail['sandbox'] = {
    id: 'sbx-failed',
    name: 'Research Sandbox',
    owner: 'fixture-owner',
    status: 'failed',
    profile: { id: 'sbp-1', revision: 1, digest: 'digest' },
    limits: { max_workspaces: 2, max_agents_per_workspace: 2 },
    last_activity_at: now,
    created_at: now,
    updated_at: now,
    revision: 1,
    failure: { class: 'retryable_transient', detail: 'Summary diagnostic' },
  };
  metrics.presentationRows = [
    { ...metricRow, sandbox_id: sandbox.id, name: sandbox.name, status: 'failed' },
  ];
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
  await new LocalUsageFilterOptions().route(page);
  let releaseRefresh: () => void = () => {};
  const refreshGate = new Promise<void>((resolve) => {
    releaseRefresh = resolve;
  });
  let detailReads = 0;
  await page.route(`**/api/v1/admin/sandboxes/${sandbox.id}`, async (route) => {
    if (++detailReads > 1) await refreshGate;
    await route.fulfill({ json: { sandbox, workspaces: [], agents: [] } });
  });
  await page.route(`**/api/v1/admin/sandboxes/${sandbox.id}/events**`, (route) =>
    route.fulfill({
      json: [
        {
          sandbox_id: sandbox.id,
          seq: 1,
          appended_at: now,
          kind: {
            type: 'workspace_failed',
            workspace_id: 'wks_route',
            failure: { class: 'retryable_transient', detail: 'Workspace diagnostic' },
          },
        },
        {
          sandbox_id: sandbox.id,
          seq: 2,
          appended_at: now,
          kind: {
            type: 'failed',
            failure: { class: 'unrecognized_class', detail: 'Other diagnostic' },
          },
        },
      ],
    }),
  );
  await page.goto('/operations?tab=sandboxes');
  const opener = page.getByRole('button', { name: `Runtime details for ${sandbox.name}` });
  await opener.focus();
  await page.keyboard.press('Enter');
  const modal = page.getByRole('dialog', { name: 'Sandbox details' });
  await expect(modal.getByText('Retryable failure', { exact: true })).toHaveCount(2);
  await expect(modal.getByText('Unknown failure category')).toBeVisible();
  await expect(modal.getByText('Workspace diagnostic')).toBeVisible();
  const ax = (await chromiumAXTree(page)).map((node) => node.name?.value);
  expect(ax).toContain('Retryable failure');
  expect(ax).toContain('Unknown failure category');
  expect(ax).not.toContain('retryable_transient');
  expect(ax).not.toContain('unrecognized_class');
  const refresh = modal.getByRole('button', { name: 'Refresh details' });
  await refresh.focus();
  await page.keyboard.press('Enter');
  await expect(refresh).toBeDisabled();
  await expect(refresh).toBeFocused();
  await page.keyboard.press('Enter');
  releaseRefresh();
  await expect(refresh).toBeEnabled();
  await expect(refresh).toBeFocused();
  expect(detailReads).toBe(2);
  await page.keyboard.press('Escape');
  await expect(opener).toBeFocused();
});

test('Skills announces settled searches and keeps the search focused', async ({
  page,
  baseURL,
}) => {
  const boundary = new SkillCatalogFixture();
  boundary.catalog = (route) => {
    const query = new URL(route.request().url()).searchParams.get('q');
    if (query === 'unavailable') return problem(route, 503, 'profile_skills_unavailable');
    return route.fulfill({ json: { items: query === 'missing' ? [] : [skill] } });
  };
  await boundary.route(page, baseURL!);
  await page.goto('/agents/agt_contract');
  const details = await openSkills(page);
  const search = details.getByRole('textbox', { name: 'Search available Ornn skills' });
  const status = details.getByRole('status').filter({ hasText: '1 skill loaded' });
  await expect(status).toBeVisible();
  const statusNode = await status.elementHandle();
  await search.fill('missing');
  await expect(
    details.getByRole('status').filter({ hasText: 'No matching Ornn skills.' }),
  ).toBeVisible();
  expect(await statusNode?.textContent()).toBe('No matching Ornn skills.');
  await expectPoliteStatus(page, 'No matching Ornn skills.');
  await expect(search).toBeFocused();
  await search.fill('unavailable');
  await expect(
    details.getByRole('heading', { name: 'Couldn’t load the skills catalog' }),
  ).toBeVisible();
  await expect(details.getByText('No matching Ornn skills.')).toHaveCount(0);
  await expect(search).toBeFocused();
  await search.clear();
  await expect(status).toBeVisible();
  await expectPoliteStatus(page, '1 skill loaded');
  await expect(search).toBeFocused();
  expect(boundary.installs).toEqual([]);
  boundary.assertReadBoundary();
});

test('Service picker shows zero matches, retains selected and required services, and clears from the keyboard', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  const services = ['chrono-llm-public', 'ornn-api', 'api-github'];
  boundary.agent = { ...boundary.agent, reach: services };
  boundary.sandbox = { ...boundary.sandbox, status: 'active', nyxid_services: services };
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/profile-authoring/services', (route) =>
    route.fulfill({
      json: [
        { id: 'api-github', name: 'GitHub' },
        { id: 'storage', name: 'Storage' },
      ],
    }),
  );
  await page.goto('/sandboxes/sbx_route?tab=access');
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  await page.getByText('Add or remove tools', { exact: true }).click();
  const access = page.getByRole('region', { name: 'Authorized tools' });
  const picker = access.getByRole('group', { name: 'Agent key scope' });
  const label = picker.locator('label').filter({ hasText: /^Search services$/ });
  const search = picker.getByRole('textbox', { name: 'Search services' });
  const status = picker.getByRole('status');
  const github = picker.getByRole('checkbox', { name: 'GitHub' });
  const storage = picker.getByRole('checkbox', { name: 'Storage' });
  const required = picker.getByRole('checkbox', { name: 'ornn-api Required' });
  await expect(status).toHaveText('Search to find services.');
  await expect(search).toHaveAccessibleDescription(/^Search to find services\./);
  await expect(label).toBeVisible();
  const labelBounds = (await label.boundingBox())!;
  const searchBounds = (await search.locator('..').boundingBox())!;
  const hintBounds = (await status.boundingBox())!;
  const rowsBounds = (await picker.getByRole('list', { name: 'Services' }).boundingBox())!;
  expect(labelBounds.height).toBeGreaterThan(1);
  expect(labelBounds.y + labelBounds.height).toBeLessThanOrEqual(searchBounds.y);
  const hintGap = hintBounds.y - (searchBounds.y + searchBounds.height);
  expect(hintGap).toBeGreaterThanOrEqual(0);
  expect(hintGap).toBeLessThanOrEqual(16);
  expect(hintBounds.y + hintBounds.height).toBeLessThanOrEqual(rowsBounds.y);
  await expect(storage).toHaveCount(0);
  await search.fill('Storage');
  await expect(status).toHaveText('1 service matches your search');
  await expect(storage).toBeVisible();
  await search.fill('missing');
  await expect(status).toHaveText('No services match your search.');
  await expectPoliteStatus(page, 'No services match your search.');
  await expect(storage).toHaveCount(0);
  await expect(github).toBeChecked();
  await expect(required).toBeChecked();
  await expect(required).toBeDisabled();
  await expect(search).toBeFocused();
  await search.press('Home');
  await search.press('Shift+End');
  await search.press('Backspace');
  await expect(status).toHaveText('Search to find services.');
  await expect(storage).toHaveCount(0);
  await expect(github).toBeChecked();
  await expect(required).toBeChecked();
  await expect(search).toBeFocused();
  expect(boundary.writes).toEqual([]);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});
