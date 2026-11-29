import { expect, test } from '@playwright/test';
import { preparationFixture, progressAt } from './preparation-simplification.fixture';

test.use({ screenshot: 'off', trace: 'off' });

test('LOCAL Shared Desktop setup stays visible while Agent detail is loading', async ({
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
  const steps = preparation.getByRole('list', { name: 'Agent setup steps' });
  const activeStep = steps.locator('[aria-current="step"]');
  let visibleDuringDetailRead = false;

  try {
    await page.goto('/agent-manager');
    await page.getByRole('button', { name: /^Cloud computer/ }).click();
    const sharedDesktop = page.getByRole('menuitemcheckbox', { name: 'Shared desktop' });
    await sharedDesktop.click();
    await expect(sharedDesktop).toBeChecked();
    await page.keyboard.press('Escape');
    await page.getByLabel('Your task', { exact: true }).fill('Synthetic Shared Desktop setup');
    await page.getByRole('button', { name: 'Start task', exact: true }).click();
    await expect(activeStep).toContainText('Sandbox');
    await expect(activeStep).toContainText('In progress');

    local.bind();
    await expect(page).toHaveURL(new RegExp(`${detailRoute}$`));
    await expect.poll(() => heldReads).toBeGreaterThan(0);
    expect(readsBeforeNavigation).toBeGreaterThan(0);

    // Take the visibility sample while the exact Agent detail response is held.
    // Waiting for visibility here would hide a navigation regression.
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

    local.report('sandbox_ready', 'ready', progressAt);
    local.report('key_scope_ready', 'running', progressAt);
  } finally {
    releaseDetail();
  }

  await expect(steps).toBeVisible();
  await expect(activeStep).toContainText('Service access');
  await expect(activeStep).toContainText('In progress');
  expect(local.creates).toHaveLength(1);
  expect(JSON.parse(local.creates[0]!.body)).toMatchObject({ machine_included: true });
  expect(local.boundary.writes).toEqual([]);
  expect(
    visibleDuringDetailRead,
    'The inline setup steps must remain visible while the Agent detail response is pending',
  ).toBe(true);
});
