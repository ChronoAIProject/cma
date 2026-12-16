import { errors, expect, test } from '@playwright/test';
import { preparationFixture } from './preparation-simplification.fixture';

test.use({ screenshot: 'off', trace: 'off' });

test('LOCAL Shared Desktop shows Service access within two seconds while Agent detail is loading', async ({
  page,
  baseURL,
}, info) => {
  const local = await preparationFixture(page, baseURL!);
  local.boundary.agent = { ...local.boundary.agent, desktop: true };

  const detailRoute = `/agents/${local.boundary.agent.id}`;
  let releaseDetail!: () => void;
  const detailMayFinish = new Promise<void>((resolve) => {
    releaseDetail = resolve;
  });
  let readsBeforeNavigation = 0;
  let heldReads = 0;
  let lifecycleReads = 0;
  page.on('request', (request) => {
    if (
      request.method() === 'GET' &&
      new URL(request.url()).pathname ===
        '/api/agent-manager/v1/agent-lifecycle/preparation-operation'
    )
      lifecycleReads += 1;
  });
  await page.route(`**/api/v1${detailRoute}`, async (route) => {
    if (route.request().method() === 'GET') {
      // Task Home must first read the admitted Agent to authorize the handoff.
      // Once the URL changes, a separate read initializes the Agent detail view.
      if (new URL(page.url()).pathname === detailRoute) {
        heldReads += 1;
        await detailMayFinish;
      } else {
        readsBeforeNavigation += 1;
      }
    }
    await route.fallback();
  });

  const preparation = page.getByRole('region', { name: 'Task preparation', exact: true });
  const closedDetails = preparation.locator('details:not([open])').getByText('Setup details');
  const summary = preparation.getByText('Setup details', { exact: true });
  const steps = preparation.getByRole('list', { name: 'Agent setup steps' });
  const activeStep = steps.locator('[aria-current="step"]');
  const serviceAccessInProgress = activeStep
    .filter({ hasText: 'Service access' })
    .getByText('In progress', { exact: true });
  const phaseDeadlineMs = 2000;
  let visibleDuringDetailRead = false;
  let phaseObservedAfterMs: number | null = null;

  try {
    await page.goto('/agent-manager');
    await page.getByRole('button', { name: /^Cloud computer/ }).click();
    const sharedDesktop = page.getByRole('menuitemcheckbox', { name: 'Shared desktop' });
    await sharedDesktop.click();
    await expect(sharedDesktop).toBeChecked();
    await page.keyboard.press('Escape');
    await page.getByLabel('Your task', { exact: true }).fill('Synthetic Shared Desktop setup');
    await page.getByRole('button', { name: 'Start task', exact: true }).click();
    await closedDetails.click();
    await expect(activeStep).toContainText('Sandbox');
    await expect(activeStep).toContainText('In progress');

    local.bind();
    await expect(page).toHaveURL(new RegExp(`${detailRoute}$`));
    await expect.poll(() => heldReads).toBeGreaterThan(0);
    expect(readsBeforeNavigation).toBeGreaterThan(0);

    await closedDetails.press('Enter', { timeout: phaseDeadlineMs });
    await expect(summary).toBeFocused();
    await expect(steps).toBeVisible({ timeout: phaseDeadlineMs });
    visibleDuringDetailRead = await steps.isVisible();
    await info.attach('setup visibility during Agent detail read', {
      contentType: 'application/json',
      body: JSON.stringify({
        detailRoute,
        readsBeforeNavigation,
        heldReads,
        visibleDuringDetailRead,
        creates: local.creates.length,
      }),
    });
    console.log(
      JSON.stringify({ detailRoute, readsBeforeNavigation, heldReads, visibleDuringDetailRead }),
    );

    const occurredAt = await page.evaluate(() => new Date().toISOString());
    const readsAtPublication = lifecycleReads;
    const publishedAt = performance.now();
    local.report('sandbox_ready', 'ready', occurredAt);
    local.report('key_scope_ready', 'running', occurredAt);
    try {
      await serviceAccessInProgress.waitFor({ state: 'visible', timeout: phaseDeadlineMs });
      phaseObservedAfterMs = performance.now() - publishedAt;
    } catch (error) {
      if (!(error instanceof errors.TimeoutError)) throw error;
    }
    const observation = {
      phaseDeadlineMs,
      phaseObservedAfterMs,
      lifecycleReadsWhileHeld: lifecycleReads - readsAtPublication,
      activeStepsWhileHeld: await activeStep.allTextContents(),
    };
    await info.attach('phase update while Agent detail was held', {
      contentType: 'application/json',
      body: JSON.stringify(observation),
    });
    console.log(JSON.stringify(observation));
  } finally {
    releaseDetail();
  }

  await expect(preparation.getByRole('textbox', { name: 'Follow-up message' })).toBeVisible();
  await expect(summary).toBeFocused();
  await expect(steps).toBeVisible();
  await expect(activeStep).toContainText('Service access');
  await expect(activeStep).toContainText('In progress');
  expect(local.creates).toHaveLength(1);
  expect(JSON.parse(local.creates[0]!.body)).toMatchObject({ machine_included: true });
  expect(local.boundary.writes).toEqual([]);
  expect(
    visibleDuringDetailRead,
    'Setup details must open while the Agent detail response is pending',
  ).toBe(true);
  expect(
    phaseObservedAfterMs ?? Infinity,
    'Service access must show In progress within two seconds while Agent detail remains pending',
  ).toBeLessThanOrEqual(phaseDeadlineMs);
});
