import { expect, test as historyTest, type Locator, type Page } from '@playwright/test';
import { holdInventoryRetry } from './agent-inventory-retry.fixture';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { documentId, LocalDocuments } from './documents.fixture';
import { expectFocusAndNextTab } from './helpers/ui-contracts';
import { ADMIN_CAPABILITIES, initialStoredSettings } from './operations-a11y-copy.fixture';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { activityPageOne } from './operations-activity-sandbox-a11y.fixture';
import { LocalUsageMetrics } from './usage-metrics.fixture';

function hold() {
  let release!: () => void;
  const wait = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { wait, release };
}

async function revealNavigation(page: Page) {
  const toggle = page.getByRole('button', { name: 'Show navigation', exact: true });
  const navigation = page.getByRole('complementary', { name: 'Application navigation' });
  await expect
    .poll(async () => (await toggle.isVisible()) || (await navigation.isVisible()))
    .toBe(true);
  if (!(await navigation.isVisible())) await toggle.click();
  await expect(navigation).toBeVisible();
}

test('LOCAL Tasks clear and Show all recover the filter keyboard position', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  await page.route('**/api/v1/sandboxes?*', (route) => route.fulfill({ json: { items: [] } }));
  await page.goto('/agent-manager');
  await revealNavigation(page);
  const navigation = page.getByRole('complementary', { name: 'Application navigation' });
  await navigation.getByRole('button', { name: 'Filter', exact: true }).press('Enter');
  const status = navigation.getByRole('button', { name: 'Agent status filter' });
  const selectWorking = async () => {
    await status.press('Enter');
    await page.getByRole('option', { name: 'Working', exact: true }).press('Enter');
  };
  await selectWorking();
  const clear = navigation.getByRole('button', { name: 'Clear filters', exact: true });
  await clear.press('Enter');
  const account = navigation.getByRole('button', { name: /Account menu for/ });
  const services = navigation.getByRole('navigation', { name: 'Services' });
  const artifacts = services.getByRole('link', { name: 'Artifacts', exact: true });
  const gateway = services.getByRole('link', { name: 'Event Gateway', exact: true });
  const expectRecovery = async (control: Locator) => {
    await expectFocusAndNextTab(page, control, artifacts);
    await expectFocusAndNextTab(page, artifacts, gateway);
    await expectFocusAndNextTab(page, gateway, account);
  };
  await expectRecovery(status);

  await selectWorking();
  const showAll = navigation.getByRole('button', { name: 'Show all', exact: true });
  await showAll.press('Enter');
  await expectRecovery(status);

  await selectWorking();
  const filter = navigation.getByRole('button', { name: 'Filter', exact: true });
  await filter.press('Enter');
  await showAll.press('Enter');
  await expectRecovery(filter);
});

test('LOCAL Environments clear restores the status filter keyboard position', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  await page.route('**/api/v1/sandboxes?*', (route) => route.fulfill({ json: { items: [] } }));
  await page.goto('/agent-manager');
  await revealNavigation(page);
  const navigation = page.getByRole('complementary', { name: 'Application navigation' });
  await navigation.getByRole('button', { name: 'Environments', exact: true }).press('Enter');
  await navigation.getByRole('button', { name: 'Filter', exact: true }).press('Enter');
  const status = navigation.getByRole('button', { name: 'Sandbox status filter' });
  await status.press('Enter');
  await page.getByRole('option', { name: 'Paused', exact: true }).press('Enter');
  const clear = navigation.getByRole('button', { name: 'Clear filters', exact: true });
  await clear.press('Enter');
  await expect(clear).toHaveCount(0);
  await expect(navigation.getByText('No environments', { exact: true })).toBeVisible();
  await expectFocusAndNextTab(
    page,
    status,
    navigation.getByRole('link', { name: 'Artifacts', exact: true }),
  );
});

test('LOCAL Agents inventory keeps valid rows alongside unfamiliar statuses', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  const known = {
    agent_id: 'agt_a',
    title: 'Ready Agent',
    status: 'ready',
    created_at: localTime,
    updated_at: localTime,
    creation_origin: 'manual',
  };
  await page.route('**/api/v1/agents/provenance**', (route) =>
    route.fulfill({
      json: {
        items: [
          known,
          { ...known, agent_id: 'agt_b', title: 'Other Agent', status: 'future_agent_state' },
        ],
      },
    }),
  );
  await page.goto('/agents');
  const inventory = page.getByRole('region', { name: 'Personal tasks', exact: true });
  const row = (name: string) =>
    inventory.getByRole('listitem').filter({
      has: page.getByRole('link', { name, exact: true }),
    });
  await expect(row('Ready Agent').getByText('Ready', { exact: true })).toBeVisible();
  await expect(row('Other Agent').getByText('Unknown status')).toBeVisible();
  await expect(inventory.getByRole('alert')).toHaveCount(0);
  await expect(inventory).not.toContainText('future_agent_state');
  expect(await inventory.ariaSnapshot()).not.toContain('future_agent_state');
});

test('LOCAL Agents inventory retry recovers to Refresh while reading', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  const retry = await holdInventoryRetry(page);
  await page.goto('/agents');
  const inventory = page.getByRole('region', { name: 'Personal tasks', exact: true });
  const refresh = inventory.getByRole('button', { name: 'Refresh', exact: true });
  const scope = inventory.getByRole('button', { name: 'Scope', exact: true });
  await retry.expectStarted(1);
  await retry.expectCompleted(1);
  await inventory.getByRole('button', { name: 'Try again', exact: true }).press('Enter');
  await retry.expectStarted(2);
  await retry.expectCompleted(1);
  await expect(inventory.getByRole('status', { name: 'Loading tasks' })).toBeVisible();
  await expectFocusAndNextTab(page, refresh, scope);
  retry.release();
  await retry.expectCompleted(2);
  const tryAgain = inventory.getByRole('button', { name: 'Try again', exact: true });
  await expect(scope).toBeFocused();
  await expect(tryAgain).toBeEnabled();
  await retry.expectStarted(2);
  await tryAgain.focus();
  await expect(tryAgain).toBeFocused();
  await page.keyboard.press('Enter');
  await retry.expectStarted(3);
  await retry.expectCompleted(3);
  await expect(inventory.getByText('No tasks', { exact: true })).toBeVisible();
  await expectFocusAndNextTab(page, refresh, scope);
});

test('LOCAL Account export keeps More Agents focused until the final page', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: 'local-owner',
        privacy_export: true,
        display_name: 'Fixture account',
      },
    }),
  );
  const pending = hold();
  let reads = 0;
  const firstPage = Array.from({ length: 20 }, (_, index) => ({
    id: `agt_${String(index + 1).padStart(2, '0')}`,
    title: `Agent ${index + 1}`,
  }));
  await page.route('**/api/v1/account/privacy-export**', async (route) => {
    const attempt = ++reads;
    if (attempt === 2) {
      await pending.wait;
      return route.fulfill({ status: 503, json: { code: 'unavailable' } });
    }
    return route.fulfill({
      json: {
        owner_subject: 'local-owner',
        data_class: 'retained_conversation',
        agents: attempt === 1 ? firstPage : [{ id: 'agt_21', title: 'Last Agent' }],
        next: attempt === 1 ? 'agt_20' : null,
      },
    });
  });
  await page.goto('/agent-manager');
  await revealNavigation(page);
  await page.getByRole('button', { name: /Account menu for/ }).press('Enter');
  await page.getByRole('menuitem', { name: 'Export account data', exact: true }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Export account data' });
  const more = dialog.getByRole('button', { name: 'More Agents', exact: true });
  const agent = dialog.getByRole('combobox', { name: 'Agent', exact: true });
  await agent.selectOption('agt_07');
  await more.press('Enter');
  await expect(more).toBeDisabled();
  await expect(more).toBeFocused();
  await page.keyboard.press('Enter');
  await expect.poll(() => reads).toBe(2);
  pending.release();
  await expect(dialog.getByRole('alert')).toContainText('Select More Agents to try again');
  await expect(more).toBeFocused();
  await more.press('Enter');
  await expect(agent.getByRole('option', { name: 'Last Agent' })).toHaveCount(1);
  await expect(agent).toHaveValue('agt_07');
  await expectFocusAndNextTab(
    page,
    agent,
    dialog.getByRole('button', { name: 'Close', exact: true }).last(),
  );
});

test('LOCAL posting a document comment restores the composer keyboard position', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.markdown = 'Document for a focus check.';
  await fixture.route(page, baseURL!);
  const pending = hold();
  await page.route('**/api/v1/documents/*/comments', async (route) => {
    if (route.request().method() === 'POST') await pending.wait;
    await route.fallback();
  });
  await page.goto(`/artifacts/${documentId}`);
  await page.getByRole('button', { name: 'Comments', exact: true }).press('Enter');
  const comments = page.getByRole('region', { name: 'Document comments' });
  const input = comments.getByRole('textbox', { name: 'Add a comment' });
  await input.fill('A synthetic comment');
  await comments.getByRole('button', { name: 'Comment', exact: true }).press('Enter');
  const posting = comments.getByRole('button', { name: 'Posting…' });
  await expect(posting).toBeFocused();
  await expect(posting).toBeDisabled();
  pending.release();
  await expect(comments.getByText('A synthetic comment', { exact: true })).toBeVisible();
  await expect(input).toHaveValue('');
  await expect(input).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(comments.getByRole('button', { name: 'Close comments', exact: true })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(input).toBeFocused();
});

test('LOCAL Operations Activity restores focus when a refresh removes the focused row', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await fixture.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, [...ADMIN_CAPABILITIES]);
  const settled = hold();
  let reads = 0;
  const first = activityPageOne[0]!;
  const next = { ...first, id: 'activity-next', recorded_at: '2026-11-30T10:00:01.000Z' };
  await page.route('**/api/v1/admin/activity?**', async (route) => {
    if (++reads === 1)
      return route.fulfill({
        json: { items: [{ ...first, recorded_at: '2026-11-30T10:00:01.000Z' }], next: null },
      });
    await settled.wait;
    return route.fulfill({ json: { items: [next], next: 'page-2' } });
  });
  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  const refresh = activity.getByRole('button', { name: 'Refresh records' });
  const detail = activity.locator('summary').filter({ hasText: 'Event time (SGT)' });
  await expect(detail).toBeVisible();
  await refresh.press('Enter');
  await detail.focus();
  settled.release();
  await expectFocusAndNextTab(page, refresh, activity.getByRole('button', { name: 'Next page' }));
});

test('LOCAL Operations Activity keeps pagination in keyboard order', async ({ page, baseURL }) => {
  const startup = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await startup.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, [...ADMIN_CAPABILITIES]);
  const first = {
    ...activityPageOne[0]!,
    recorded_at: '2026-11-30T10:00:01.000Z',
  };
  await page.route('**/api/v1/admin/activity?**', (route) => {
    const last = new URL(route.request().url()).searchParams.has('cursor');
    return route.fulfill({
      json: {
        items: [last ? { ...first, id: 'activity-last' } : first],
        next: last ? null : 'page-2',
      },
    });
  });
  await page.goto('/operations?tab=activity');
  const activity = page.getByRole('region', { name: 'Operator activity' });
  const next = activity.getByRole('button', { name: 'Next page' });
  const previous = activity.getByRole('button', { name: 'Previous page' });
  const results = activity.getByRole('region', { name: 'Activity', exact: true });
  for (let repetition = 0; repetition < 2; repetition += 1) {
    await expect(next).toBeEnabled();
    await next.press('Enter');
    await expect(previous).toBeEnabled();
    await expect(next).toBeDisabled();
    await expectFocusAndNextTab(page, next, results);
    await previous.press('Enter');
    await expect(next).toBeEnabled();
    await expect(previous).toBeDisabled();
    await expectFocusAndNextTab(page, previous, next);
  }
});

test('LOCAL spend policy removal keeps the next row or Add in keyboard order', async ({
  page,
  baseURL,
}) => {
  const startup = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await startup.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);
  const settings = initialStoredSettings();
  await page.route('**/api/v1/admin/settings', (route) => route.fulfill({ json: settings }));
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({
      json: { metering_enabled: false, settings_revision: settings.revision },
    }),
  );
  await page.goto('/operations?tab=settings&section=service-configuration');
  const owners = page.getByRole('region', { name: 'Owner overrides', exact: true });
  await owners.getByRole('button', { name: 'Edit Owner overrides' }).press('Enter');
  const addOwner = owners.getByRole('button', { name: 'Add owner override', exact: true });
  await addOwner.press('Enter');
  await addOwner.press('Enter');
  const secondOwner = owners.getByLabel('Owner override 2: owner ID', { exact: true });
  await expect(secondOwner).toBeFocused();
  await secondOwner.fill('fixture-owner');
  await expect(secondOwner).toBeFocused();
  const removeOwner = owners.getByRole('button', { name: 'Remove owner override 1' });
  await removeOwner.press('Enter');
  const firstOwner = owners.getByLabel('Owner override 1: owner ID', { exact: true });
  await expect(firstOwner).toHaveValue('fixture-owner');
  await expectFocusAndNextTab(
    page,
    firstOwner,
    owners.getByLabel('Owner override 1: Per-owner daily cap (accounting units)', {
      exact: true,
    }),
  );
  await removeOwner.press('Enter');
  await expectFocusAndNextTab(
    page,
    addOwner,
    owners.getByRole('button', { name: 'Cancel Owner overrides', exact: true }),
  );

  const models = page.getByRole('region', { name: 'Request models', exact: true });
  await models.getByRole('button', { name: 'Edit Request models' }).press('Enter');
  const addModel = models.getByRole('button', { name: 'Add request model', exact: true });
  await addModel.press('Enter');
  await expect(models.getByLabel('Request model 1: model name')).toBeFocused();
  await models.getByRole('button', { name: 'Remove request model 1' }).press('Enter');
  await expectFocusAndNextTab(
    page,
    addModel,
    models.getByRole('button', { name: 'Cancel Request models', exact: true }),
  );
});

test('LOCAL document save retry returns to the title after acknowledgement', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalDocuments();
  fixture.markdown = 'Document for a focus check.';
  fixture.saveFailures = 1;
  await fixture.route(page, baseURL!);
  await page.goto(`/artifacts/${documentId}`);
  const title = page.getByRole('textbox', { name: 'Document title' });
  await title.fill('Revised title');
  await page.getByRole('button', { name: 'Save', exact: true }).press('Enter');
  const retry = page.getByRole('button', { name: 'Retry same save', exact: true });
  await expect(retry).toBeEnabled();
  await retry.press('Enter');
  await expect(retry).toHaveCount(0);
  await expectFocusAndNextTab(page, title, page.getByRole('button', { name: 'Edit', exact: true }));
  expect(fixture.writes).toHaveLength(2);
  expect(fixture.writes[0]?.key).toBe(fixture.writes[1]?.key);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    historyTest(
      `LOCAL Personal inventory restores entry status on Back at ${width}px in ${theme}`,
      async ({ page, baseURL }, info) => {
        const boundary = new LocalStartup();
        const paused = { ...boundary.agent, title: 'Paused example', status: 'paused' } as const;
        const ready = {
          ...boundary.agent,
          id: 'agt_ready',
          title: 'Ready example',
          status: 'ready',
        } as const;
        boundary.agent = paused;
        boundary.otherAgents = [ready];
        const summary = boundary.workspace.agents.find(({ id }) => id === paused.id)!;
        boundary.workspace = {
          ...boundary.workspace,
          agents: [
            { ...summary, title: paused.title, status: paused.status },
            { ...summary, id: ready.id, title: ready.title, status: ready.status },
          ],
          agent_count: 2,
        };
        await boundary.route(page, baseURL!);
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const rows = [paused, ready].map(({ id, title, status }) => ({
          agent_id: id,
          title,
          status,
          creation_origin: 'manual',
          created_at: localTime,
          updated_at: localTime,
        }));
        const statuses: (string | null)[] = [];
        await page.route('**/api/v1/agents/provenance?*', (route) => {
          const params = new URL(route.request().url()).searchParams;
          expect(params.has('shared')).toBe(false);
          expect(params.has('organization')).toBe(false);
          const status = params.get('status');
          statuses.push(status);
          return route.fulfill({
            json: { items: rows.filter((row) => status === null || row.status === status) },
          });
        });
        const inventory = page.getByRole('region', { name: 'Personal tasks', exact: true });
        const scope = inventory.getByRole('button', { name: 'Scope' });
        const filter = inventory.getByRole('button', { name: 'Task status' });
        const list = inventory.getByRole('list', { name: 'Tasks in this scope' });
        const links = list.getByRole('link');
        for (const [label, agent] of [
          ['Paused', paused],
          ['Ready', ready],
        ] as const) {
          await page.goto('/agents');
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          await expect(filter).toHaveText('All statuses');
          await expect(links).toHaveCount(2);
          const length = await page.evaluate(() => history.length);
          await filter.press('Enter');
          await page.getByRole('option', { name: label, exact: true }).press('Enter');
          await expect(filter).toBeFocused();
          await expect(links).toHaveText([agent.title]);
          expect(await page.evaluate(() => history.length)).toBe(length);
          await links.press('Enter');
          await expect(page).toHaveURL(new URL(`/agents/${agent.id}`, baseURL).href);
          await expect(page).toHaveTitle(new RegExp(agent.title));
          for (const documentReload of [false, true]) {
            const beforeReturn = statuses.length;
            await (documentReload ? page.reload() : page.goBack());
            await expect(page).toHaveURL(new URL('/agents', baseURL).href);
            await expect(scope).toHaveText('Personal');
            await expect(filter).toHaveText(label);
            await expect(links).toHaveText([agent.title]);
            expect(statuses.slice(beforeReturn)).toEqual([agent.status]);
            if (!documentReload)
              await page.screenshot({
                path: info.outputPath(`back-${agent.status}.png`),
                animations: 'disabled',
              });
          }
          await page.goForward();
          await expect(page).toHaveURL(new URL(`/agents/${agent.id}`, baseURL).href);
          await expect(page).toHaveTitle(new RegExp(agent.title));
        }
        expect(boundary.writes).toEqual([]);
        expect(boundary.errors).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
      },
    );
  }
}
