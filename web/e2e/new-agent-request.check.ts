import { expect, test, type Page } from '@playwright/test';
import { newAgentRequestFixture } from './new-agent-request.fixture';
import { registerRedesignHomeCases } from './redesign-home.cases';
import { LocalStartup } from './agent-startup-fixtures';
import { noEffects, taskAdmission } from './resource-lifecycle.fixture';

registerRedesignHomeCases();

test('LOCAL duplicated task draft starts once and retains its key after a capacity refusal', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  boundary.sandbox = {
    ...boundary.sandbox,
    status: 'active',
    lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
  };
  let closed = false;
  let completed = false;
  const attempts: { key: string; body: unknown }[] = [];
  const admitted = new Map<string, { id: string; agentId: string }>();
  let releaseRace = () => {};
  const bothRequests = new Promise<void>((resolve) => {
    releaseRace = resolve;
  });

  const installRoutes = async (tab: Page) => {
    await boundary.route(tab, baseURL!);
    await taskAdmission(tab);
    await tab.route('**/api/v1/sandboxes/capacity', (route) =>
      route.fulfill({
        json: {
          resource: 'sandbox',
          limit: closed ? 0 : 2,
          live: 1,
          available: closed ? 0 : 1,
          counts_by_status: { active: 1 },
          observed_at: new Date().toISOString(),
        },
      }),
    );
    await tab.route('**/api/agent-manager/v1/agents', async (route) => {
      expect(route.request().method()).toBe('POST');
      const key = route.request().headers()['idempotency-key'];
      if (!key) throw new Error('Create request did not include an idempotency key');
      attempts.push({ key, body: route.request().postDataJSON() });
      const racing = attempts.length <= 2;
      if (attempts.length === 2) releaseRace();
      if (racing) await bothRequests;
      if (racing && tab === page) {
        closed = true;
        return route.fulfill({
          status: 429,
          contentType: 'application/problem+json',
          json: {
            type: 'about:blank',
            title: 'Too Many Requests',
            status: 429,
            detail: 'The owner has reached the live resource limit.',
            code: 'sandbox_limit_reached',
            limit: 0,
            live: 1,
          },
        });
      }
      const original = admitted.get(key);
      if (original) {
        return completed
          ? route.fulfill({
              status: 200,
              json: { id: original.id, status: 'ready', agent_id: original.agentId },
            })
          : route.fulfill({ status: 202, json: { id: original.id, status: 'running' } });
      }
      const id = `draft-operation-${admitted.size + 1}`;
      const agentId = `agt_draft_${admitted.size + 1}`;
      admitted.set(key, { id, agentId });
      boundary.otherAgents = [
        ...boundary.otherAgents,
        {
          ...boundary.agent,
          id: agentId,
          status: 'starting',
          sandbox: { ...boundary.agent.sandbox, status: 'active' },
          worktree: { ...boundary.agent.worktree, id: `wkt_draft_${admitted.size}` },
          bootstrap: {
            operation_id: id,
            sandbox_id: boundary.sandbox.id,
            workspace_id: boundary.workspace.id,
          },
        },
      ];
      return route.fulfill({ status: 202, json: { id, status: 'queued' } });
    });
    await tab.route('**/api/agent-manager/v1/agent-lifecycle/draft-operation-*', (route) => {
      const id = new URL(route.request().url()).pathname.split('/').at(-1);
      const receipt = [...admitted.values()].find((entry) => entry.id === id);
      if (!receipt) return route.fallback();
      return route.fulfill({
        json: {
          id,
          status: completed ? 'succeeded' : 'running',
          phase: completed ? 'completed' : 'agent_startup',
          agent_id: receipt.agentId,
          events: [],
        },
      });
    });
  };

  const duplicate = async () => {
    const popup = page.waitForEvent('popup');
    await page.evaluate(() => {
      window.open('about:blank');
    });
    const tab = await popup;
    await installRoutes(tab);
    await tab.goto('/agent-manager');
    return tab;
  };
  const task = (tab: Page) => tab.getByLabel('Your task');
  const start = (tab: Page) => tab.getByRole('button', { name: 'Start task', exact: true });
  const text = 'Keep this task after the operator cutoff';

  await installRoutes(page);
  await page.goto('/agent-manager');
  await task(page).fill(text);
  const copy = await duplicate();
  const lateCopy = await duplicate();
  await expect(task(copy)).toHaveValue(text);
  await Promise.all([start(page).click(), start(copy).click()]);
  await expect(page.getByText(/The Sandbox environment limit is now reached/)).toBeVisible();
  expect(attempts).toHaveLength(2);
  expect(attempts[1]!.key, 'duplicated draft uses the same creation key').toBe(attempts[0]!.key);
  expect(attempts[1]!.body).toEqual(attempts[0]!.body);
  await expect(copy).toHaveURL(/\/agents\/agt_draft_1$/);

  await expect(start(page)).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Recover original task' })).toHaveCount(0);
  await page.reload();
  await expect(task(page)).toHaveValue(text);
  await expect(start(page)).toBeDisabled();
  const edited = await duplicate();
  await task(edited).fill('Start a different task instead');
  closed = false;
  for (const tab of [page, edited]) {
    await tab.getByRole('button', { name: 'Refresh Sandbox capacity' }).click();
    await expect(start(tab)).toBeEnabled();
  }
  expect(attempts).toHaveLength(2);

  await start(page).click();
  await expect(page).toHaveURL(/\/agents\/agt_draft_1$/);
  expect(attempts).toHaveLength(3);
  expect(attempts[2]).toEqual(attempts[0]);
  expect(admitted.size).toBe(1);

  await start(edited).click();
  await expect(edited).toHaveURL(/\/agents\/agt_draft_2$/);
  expect(attempts[3]!.key).not.toBe(attempts[0]!.key);
  expect(attempts[3]!.body).toMatchObject({ initial_message: 'Start a different task instead' });

  completed = true;
  boundary.otherAgents = boundary.otherAgents.map((agent) => ({
    ...agent,
    first_message: {
      state: 'execution_observed',
      purpose: 'task',
      queued_at: '2026-11-22T05:58:00Z',
    },
  }));
  await start(lateCopy).click();
  await expect(lateCopy).toHaveURL(/\/agents\/agt_draft_1$/);
  expect(attempts[4]).toEqual(attempts[0]);
  expect(admitted.size).toBe(2);
  await page.reload();
  await expect
    .poll(() =>
      page.evaluate(() =>
        Object.keys(sessionStorage).some((key) => key.startsWith('cma:agent-recovery:')),
      ),
    )
    .toBe(false);
  await page
    .getByRole('complementary', { name: 'Application navigation' })
    .getByRole('button', { name: 'New agent', exact: true })
    .click();
  await expect(task(page)).toHaveValue('');
  await task(page).fill(text);
  await start(page).click();
  await expect(page).toHaveURL(/\/agents\/agt_draft_3$/);
  expect(attempts[5]!.key).not.toBe(attempts[0]!.key);
  expect(attempts[5]!.body).toEqual(attempts[0]!.body);
  expect(attempts).toHaveLength(6);
  expect(admitted.size).toBe(3);
  noEffects(boundary);
});

for (const status of ['provisioning', 'active'] as const) {
  test(`LOCAL New agent keeps hello independent of a bound ${status} Agent`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width: 1440, height: 1100 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const local = await newAgentRequestFixture(page, baseURL!, status);
    const { fixture, creates } = local;
    await page.goto(`/agents/${fixture.agent.id}`);
    await expect(page.getByRole('heading', { name: 'Preparing your Agent' })).toBeVisible();
    local.delay();
    await expect.poll(local.held).toBe(true);
    const newAgent = page
      .getByRole('complementary', { name: 'Application navigation' })
      .getByRole('button', { name: 'New agent', exact: true });
    await newAgent.click();
    await expect(page).toHaveURL(/\/agent-manager$/);
    const task = page.getByLabel('Your task');
    const start = page.getByRole('button', { name: 'Start task', exact: true });
    await task.fill('hello');
    await expect(start).toBeEnabled();
    await expect(page.getByRole('region', { name: 'Original request' })).toHaveCount(0);
    await expect(page.getByText('Preparing a cloud computer for your Agent…')).toHaveCount(0);
    await page.clock.install();
    local.release();
    await page.clock.runFor(30_000);
    await expect(page).toHaveURL(/\/agent-manager$/);
    await expect(task).toHaveValue('hello');
    await expect(start).toBeEnabled();
    await page.clock.resume();
    await newAgent.click();
    await page.goBack();
    await expect(page).toHaveURL(/\/agent-manager$/);
    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`/agents/${fixture.agent.id}$`));
    await expect(page.getByRole('heading', { name: 'Preparing your Agent' })).toBeVisible();
    await page.goForward();
    await expect(page).toHaveURL(/\/agent-manager$/);
    await page.reload();
    await expect(task).toHaveValue('hello');
    await expect(start).toBeEnabled();
    expect(creates).toEqual([]);
    expect(fixture.writes).toEqual([]);
    const journalBefore = await page.evaluate(() => {
      const key = Object.keys(sessionStorage).find((key) => key.startsWith('cma:agent-recovery:'));
      return key ? sessionStorage.getItem(key) : null;
    });
    expect(JSON.parse(journalBefore!).intent).toMatchObject({
      key: 'retained-old-request',
      agentId: fixture.agent.id,
      receipt: { id: 'old-operation' },
    });
    const accepted = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' &&
        new URL(response.url()).pathname === '/api/agent-manager/v1/agents',
    );
    await start.click();
    expect((await accepted).status()).toBe(202);
    await expect.poll(() => creates.length).toBe(1);
    expect(creates[0]!.body).toEqual({ name: 'New task', initial_message: 'hello' });
    expect(creates[0]!.key).toBeTruthy();
    expect(creates[0]!.key).not.toBe('retained-old-request');
    const retainedCreation = () =>
      page.evaluate(() => {
        const key = `cma:agent-creation:${JSON.stringify([location.origin, 'local-owner'])}`;
        return sessionStorage.getItem(key);
      });
    await expect
      .poll(async () => JSON.parse((await retainedCreation()) ?? 'null')?.intent?.receipt?.id)
      .toBe('new-operation');
    const creationBeforeReload = await retainedCreation();
    expect(JSON.parse(creationBeforeReload!).intent).toMatchObject({
      key: creates[0]!.key,
      body: creates[0]!.body,
      receipt: { id: 'new-operation', status: 'queued' },
    });
    await expect(page.getByRole('region', { name: 'Original request' })).toContainText('hello');
    await page.reload();
    await expect(page.getByRole('region', { name: 'Original request' })).toContainText('hello');
    await expect(page).toHaveURL(/\/agent-manager$/);
    expect(creates).toHaveLength(1);
    expect(await retainedCreation()).toBe(creationBeforeReload);
    const journalAfter = await page.evaluate(() => {
      const key = Object.keys(sessionStorage).find((key) => key.startsWith('cma:agent-recovery:'));
      return key ? sessionStorage.getItem(key) : null;
    });
    expect(journalAfter).toBe(journalBefore);
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
    expect(fixture.unexpected).toEqual([]);
  });
}
