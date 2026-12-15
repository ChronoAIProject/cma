import { test, expect } from '@playwright/test';
import { join } from 'node:path';
import { LocalStartup } from './agent-startup-fixtures';

const baseline = ['chrono-llm-public', 'ornn-api'];
const expanded = ['api-github', ...baseline];

for (const colorScheme of ['light', 'dark'] as const) {
  test(`LOCAL requestable catalog stages Lean4Human in ${colorScheme}`, async ({
    page,
    baseURL,
  }) => {
    const viewport = process.env.CMA_PICKER_CAPTURE_MOBILE
      ? { width: 390, height: 844 }
      : { width: 1440, height: 900 };
    await page.setViewportSize(viewport);
    await page.emulateMedia({ colorScheme, reducedMotion: 'reduce' });
    await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), colorScheme);
    const boundary = new LocalStartup();
    const storage = { id: 'file-storage', catalog_id: 'catalog-storage', name: 'File Storage' };
    const activeScope = [...baseline, storage.id];
    boundary.agent = { ...boundary.agent, reach: activeScope };
    boundary.sandbox = { ...boundary.sandbox, status: 'active', nyxid_services: activeScope };
    await boundary.route(page, baseURL!);
    const catalogViews: (string | null)[] = [];
    await page.route('**/api/v1/profile-authoring/services*', (route) => {
      const view = new URL(route.request().url()).searchParams.get('view');
      catalogViews.push(view);
      if (view === null) return route.fulfill({ json: [storage] });
      return route.fulfill({
        json: {
          view: 'requestable',
          complete: true,
          items: [
            { id: 'chrono-llm-public', catalog_id: 'catalog-model', name: 'CMA model access' },
            { id: 'ornn-api', catalog_id: 'catalog-ornn', name: 'Ornn' },
            storage,
            {
              id: 'lean4human',
              catalog_id: 'catalog-lean4human',
              name: 'Lean4Human',
              auth_method: 'none',
              connected: false,
            },
          ],
        },
      });
    });
    await page.route('**/auth/connections/check', (route) => {
      const services = route.request().postDataJSON().target.services as string[] | undefined;
      const missing = services?.includes('lean4human') ?? false;
      return route.fulfill({
        json: {
          owner: 'local-owner',
          ready: !missing,
          checked_at: '2026-12-01T00:00:00Z',
          services: [],
        },
      });
    });
    await page.route('**/api/agent-manager/v1/agents/*/service-access', () => {
      throw new Error('Selecting services must not write access');
    });

    await page.goto('/sandboxes/sbx_route?tab=access');
    await page.getByText('Add or remove tools', { exact: true }).click();
    if (colorScheme === 'dark') {
      await expect(page.locator('body')).toHaveAttribute('data-ds-dark-theme', '');
    } else {
      await expect(page.locator('body')).not.toHaveAttribute('data-ds-dark-theme', '');
    }
    const access = page.getByRole('region', { name: 'Authorized tools' });
    const search = access.getByRole('searchbox', { name: 'Search services' });
    const select = access.getByRole('button', { name: 'Select Lean4Human' });
    const remove = access.getByRole('button', { name: 'Remove Lean4Human' });
    const fixed = access.getByRole('list', { name: 'Services' });
    const activeGrant = fixed.getByRole('listitem').filter({ hasText: 'File Storage' });
    const save = access.getByRole('button', { name: 'Save scope' });
    await expect(access.getByRole('list', { name: '', exact: true })).toContainText('File Storage');
    await expect(fixed.getByText('CMA model access')).toBeVisible();
    await expect(fixed.getByRole('listitem').filter({ hasText: 'Ornn' })).toContainText('Required');
    await expect(activeGrant).toContainText('Already granted');
    await expect(fixed.getByRole('button')).toHaveCount(0);
    await expect(access.getByRole('checkbox')).toHaveCount(0);

    const captures = process.env.CMA_PICKER_CAPTURES;
    const capture = async (state: string) => {
      if (!captures) return;
      await page.evaluate(async () => {
        await document.fonts.ready;
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      });
      await page.screenshot({
        path: join(captures, `app-${state}-${viewport.width}-${colorScheme}.png`),
        animations: 'disabled',
      });
    };
    await search.fill('Lean4Human');
    await expect(access.getByText('1 service matches your search.', { exact: true })).toBeVisible();
    await expect(access.getByText('Connection required', { exact: true })).toBeVisible();
    await expect(select).toBeEnabled();
    await capture('p1');
    await search.fill('Library sync');
    await expect(access.getByText('No services match your search.', { exact: true })).toBeVisible();
    await expect(select).toHaveCount(0);
    await expect(fixed.getByRole('listitem').filter({ hasText: 'Ornn' })).toContainText('Required');
    await expect(activeGrant).toContainText('Already granted');
    await capture('p1-no-match');

    await search.fill('Lean4Human');
    const selectPosition = await select.evaluate((button) => {
      const { right, top } = button.getBoundingClientRect();
      return { right, top };
    });
    await select.press('Enter');
    await expect(access.getByText('Selected for review · Connection required')).toBeVisible();
    await expect(remove).toBeFocused();
    const removePosition = await remove.evaluate((button) => {
      const { right, top } = button.getBoundingClientRect();
      return { right, top };
    });
    expect(Math.abs(removePosition.right - selectPosition.right)).toBeLessThanOrEqual(1);
    if (viewport.width === 1440) {
      expect(Math.abs(removePosition.top - selectPosition.top)).toBeLessThanOrEqual(1);
    }
    await expect(save).toBeDisabled();
    await expect(
      access.getByRole('button', { name: 'Connect services before saving' }),
    ).toBeVisible();
    await capture('p1-selected');
    await search.fill('Library sync');
    await expect(access.getByText('No services match your search.', { exact: true })).toBeVisible();
    await expect(remove).toBeEnabled();
    await remove.press('Enter');
    await expect(remove).toHaveCount(0);
    await expect(search).toBeFocused();
    await expect(save).toBeDisabled();

    await search.fill('File Storage');
    const removeGrant = access.getByRole('button', { name: 'Remove File Storage' });
    await expect(removeGrant).toBeEnabled();
    await expect(activeGrant).toHaveCount(0);
    await removeGrant.press('Enter');
    const restoreGrant = access.getByRole('button', { name: 'Select File Storage' });
    await expect(restoreGrant).toBeFocused();
    await expect(save).toBeEnabled();
    await restoreGrant.press('Enter');
    await expect(save).toBeDisabled();
    expect(catalogViews).toContain('requestable');
    expect(boundary.writes).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}

test('LOCAL live Sandbox catalog recovery requires explicit Save and rereads the confirmed shared scope', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.agent = { ...boundary.agent, reach: baseline };
  boundary.sandbox = { ...boundary.sandbox, status: 'active', nyxid_services: baseline };
  await boundary.route(page, baseURL!);
  let failCatalog = true;
  let catalogReads = 0;
  await page.route('**/api/v1/profile-authoring/services', (route) => {
    catalogReads++;
    return failCatalog
      ? route.fulfill({
          status: 503,
          json: {
            code: 'profile_services_unavailable',
            detail: '<html>private-catalog-diagnostic</html>',
          },
        })
      : route.fulfill({
          json: [
            {
              id: 'api-github',
              name: 'GitHub',
              detail_url: 'https://catalog.example.test/services/catalog-github',
            },
          ],
        });
  });
  const writes: { path: string; key?: string; body: unknown }[] = [];
  let status: 'pending' | 'succeeded' = 'pending';
  const receipt = () => ({
    id: 'access-local',
    agent_id: boundary.agent.id,
    status,
    services: expanded,
    reason: 'Owner revised scope.',
  });
  await page.route('**/api/agent-manager/v1/agents/agt_contract/service-access', (route) => {
    expect(route.request().method()).toBe('PUT');
    writes.push({
      path: new URL(route.request().url()).pathname,
      key: route.request().headers()['idempotency-key'],
      body: route.request().postDataJSON(),
    });
    return route.fulfill({ status: 202, json: receipt() });
  });
  await page.route('**/api/agent-manager/v1/agents/agt_contract/access-requests', (route) =>
    route.fulfill({ json: { items: writes.length ? [receipt()] : [] } }),
  );
  await page.goto('/sandboxes/sbx_route?tab=access');
  await page.getByText('Add or remove tools', { exact: true }).click();
  const access = page.getByRole('region', { name: 'Authorized tools' });
  await expect(
    access.getByText('The catalog is temporarily unavailable. Try again.'),
  ).toBeVisible();
  const search = access.getByLabel('Search services', { exact: true });
  const github = access.getByRole('checkbox', { name: 'GitHub' });
  await expect(search).toBeDisabled();
  await expect(page.locator('body')).not.toContainText('private-catalog-diagnostic');
  expect(writes).toEqual([]);
  failCatalog = false;
  await access.getByRole('button', { name: 'Try again', exact: true }).click();
  await search.fill('GitHub');
  await expect(github).toBeEnabled();
  expect(catalogReads).toBeGreaterThanOrEqual(2);
  expect(writes).toEqual([]);
  await page.reload();
  await page.getByText('Add or remove tools', { exact: true }).click();
  await expect(access.getByText('Search to find services.')).toBeVisible();
  await expect(github).toHaveCount(0);
  await search.fill('GitHub');
  await expect(github).toBeEnabled();
  expect(writes).toEqual([]);
  await github.check();
  await expect(
    access.getByText('These services are shared by all Agents in this Sandbox.'),
  ).toBeVisible();
  expect(writes).toEqual([]);
  await access.getByRole('button', { name: 'Save scope' }).click();
  await expect(access.getByText('Updating the key and notifying your Agent…')).toBeVisible();
  await expect(access.getByText('Agent key updated. Your Agent has been notified.')).toHaveCount(0);
  expect(writes).toHaveLength(1);
  expect(writes[0]?.body).toEqual({
    services: [...baseline, 'api-github'],
    expected_services: baseline,
  });
  expect(writes[0]?.key).toBeTruthy();
  status = 'succeeded';
  boundary.agent = { ...boundary.agent, reach: expanded };
  boundary.sandbox = { ...boundary.sandbox, nyxid_services: expanded };
  await expect(access.getByText('Agent key updated. Your Agent has been notified.')).toBeVisible();
  await page.reload();
  await page.getByText('Add or remove tools', { exact: true }).click();
  await expect(github).toBeChecked();
  for (const service of baseline) {
    await expect(access.getByRole('checkbox', { name: `${service} Required` })).toBeChecked();
    await expect(access.getByRole('checkbox', { name: `${service} Required` })).toBeDisabled();
  }
  await page.route('**/api/v1/agents/agt_contract/channel-usage', (route) =>
    route.fulfill({
      json: {
        agent_id: 'agt_contract',
        channel_usage: {
          active: false,
          has_history: false,
          first_used_at: null,
          last_used_at: null,
        },
      },
    }),
  );
  boundary.otherAgents = [boundary.agent];
  boundary.agent = {
    ...boundary.agent,
    id: 'agt_second',
    worktree: { ...boundary.agent.worktree, id: 'wkt_second' },
  };
  await page.goto('/agents/agt_second');
  await page.getByRole('link', { name: /^Sandbox ·/ }).click();
  await page.getByRole('tab', { name: 'Tools & Skills' }).click();
  const tools = page.getByRole('region', { name: 'Authorized tools' });
  await expect(tools.getByRole('link', { name: 'GitHub' })).toBeVisible();
  expect(writes).toHaveLength(1);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
