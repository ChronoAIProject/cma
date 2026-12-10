import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { expect, type Locator, type Page } from '@playwright/test';
import type { PlatformSettings, StoredPlatformSettings } from '@cma/client';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { ADMIN_CAPABILITIES, initialStoredSettings } from './operations-a11y-copy.fixture';

async function buttonNamesInAXTree(page: Page): Promise<readonly string[]> {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send('Accessibility.getFullAXTree');
    return nodes
      .filter((node) => !node.ignored && node.role?.value === 'button')
      .map((node) => String(node.name?.value ?? '').trim());
  } finally {
    await cdp.detach();
  }
}

async function activeElementTag(page: Page): Promise<string> {
  return page.evaluate(() => document.activeElement?.tagName ?? '');
}

async function expectFocusedControl(control: Locator) {
  await expect(control).toBeFocused();
}

async function routeSettings(page: Page, initial: StoredPlatformSettings) {
  let stored = initial;
  const writes: { expected_revision: number; settings: PlatformSettings }[] = [];
  await page.route('**/api/v1/admin/settings', async (route) => {
    if (route.request().method() === 'PUT') {
      const body = route.request().postDataJSON() as {
        expected_revision: number;
        settings: PlatformSettings;
      };
      expect(body.expected_revision).toBe(stored.revision);
      writes.push(body);
      stored = { ...stored, revision: stored.revision + 1, settings: body.settings };
    }
    await route.fulfill({ json: stored });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({ json: { metering_enabled: false, settings_revision: stored.revision } }),
  );
  return { writes };
}

test('LOCAL #4950 Collection editors recover from empty and last-row removal states while keeping focus in card and preserving unrelated drafts', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);
  const { writes } = await routeSettings(page, initialStoredSettings());

  await page.goto('/operations?tab=settings&section=service-configuration');
  await expect(page.getByRole('navigation', { name: 'Settings overview' })).toBeVisible();

  const ownersCard = page.getByRole('region', { name: 'Owner overrides', exact: true });
  const modelsCard = page.getByRole('region', { name: 'Request models', exact: true });
  const retentionCard = page.getByRole('region', { name: 'Agent log retention', exact: true });

  // Unrelated draft that must survive every collection cancellation.
  await retentionCard.getByRole('button', { name: 'Edit Agent log retention' }).click();
  const retentionInput = retentionCard.getByLabel('Agent log retention (days)');
  await retentionInput.fill('45');

  // Owner overrides: empty Add-only Cancel button (DOM + CDP AXTree) -> restores Edit + focus.
  await ownersCard.getByRole('button', { name: 'Edit Owner overrides' }).click();
  const cancelOwners = ownersCard.getByRole('button', { name: 'Cancel Owner overrides' });
  await expect(cancelOwners).toBeVisible();
  await expect(cancelOwners).toHaveText('Cancel');
  if (info.project.use.browserName === 'chromium') {
    const axButtons = await buttonNamesInAXTree(page);
    expect(axButtons).toContain('Cancel Owner overrides');
    expect(axButtons).not.toContain('Cancel');
  }
  await cancelOwners.click();
  const editOwners = ownersCard.getByRole('button', { name: 'Edit Owner overrides' });
  await expectFocusedControl(editOwners);

  // Owner overrides: Add two rows, remove first (focus stays in remaining row), remove final (focus -> Add, not body), Escape restores Edit + focus.
  await editOwners.click();
  await ownersCard.getByRole('button', { name: 'Add owner override' }).click();
  await expectFocusedControl(ownersCard.getByLabel('Owner override 1: owner ID'));
  await ownersCard.getByRole('button', { name: 'Add owner override' }).click();
  await expectFocusedControl(ownersCard.getByLabel('Owner override 2: owner ID'));

  await ownersCard.getByRole('button', { name: 'Remove owner override 1' }).click();
  expect(await activeElementTag(page)).not.toBe('BODY');
  await expectFocusedControl(ownersCard.getByLabel('Owner override 1: owner ID'));

  await ownersCard.getByRole('button', { name: 'Remove owner override 1' }).click();
  expect(await activeElementTag(page)).not.toBe('BODY');
  await expectFocusedControl(ownersCard.getByRole('button', { name: 'Add owner override' }));
  await expect(cancelOwners).toBeVisible();

  await page.keyboard.press('Escape');
  await expectFocusedControl(editOwners);
  await expect(ownersCard.getByText('None')).toBeVisible();
  await expect(ownersCard.getByRole('button', { name: 'Add owner override' })).toHaveCount(0);
  await expect(retentionInput).toHaveValue('45');

  // Request models: empty state Escape recovery, then Add -> Remove last row (focus -> Add, not body) -> Cancel button restores Edit + focus.
  await modelsCard.getByRole('button', { name: 'Edit Request models' }).click();
  const cancelModels = modelsCard.getByRole('button', { name: 'Cancel Request models' });
  await expect(cancelModels).toBeVisible();
  await expect(cancelModels).toHaveText('Cancel');
  if (info.project.use.browserName === 'chromium') {
    const axButtons = await buttonNamesInAXTree(page);
    expect(axButtons).toContain('Cancel Request models');
    expect(axButtons).not.toContain('Cancel');
  }
  await page.keyboard.press('Escape');
  const editModels = modelsCard.getByRole('button', { name: 'Edit Request models' });
  await expectFocusedControl(editModels);

  await editModels.click();
  await modelsCard.getByRole('button', { name: 'Add request model' }).click();
  await expectFocusedControl(modelsCard.getByLabel('Request model 1: model name'));
  await modelsCard.getByRole('button', { name: 'Remove request model 1' }).click();
  expect(await activeElementTag(page)).not.toBe('BODY');
  await expectFocusedControl(modelsCard.getByRole('button', { name: 'Add request model' }));
  await expect(cancelModels).toBeVisible();

  await cancelModels.click();
  await expectFocusedControl(editModels);
  await expect(modelsCard.getByText('None')).toBeVisible();
  await expect(modelsCard.getByRole('button', { name: 'Add request model' })).toHaveCount(0);
  await expect(retentionInput).toHaveValue('45');

  expect(writes).toHaveLength(0);
  await page.getByRole('button', { name: 'Save settings' }).click();
  await expect(page.getByText('Settings saved at revision 5.')).toBeVisible();
  expect(writes).toHaveLength(1);
  expect(writes[0]!.settings.retention.agent_log_days).toBe(45);
  expect(writes[0]!.settings.model_budget).toMatchObject({ owners: [], request_models: [] });
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #4953 Scalar editors expose unique Cancel buttons in DOM and AXTree and isolate Cancel/Escape focus and drafts', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);

  const baseStored = initialStoredSettings();
  const initial: StoredPlatformSettings = {
    ...baseStored,
    settings: {
      ...baseStored.settings,
      inactivity: { auto_pause_enabled: true, pause_after_seconds: 900 },
      usage_reporting: { measured_visible: false },
    },
  };
  const { writes } = await routeSettings(page, initial);

  await page.goto('/operations?tab=settings&section=service-configuration');
  await expect(page.getByRole('navigation', { name: 'Settings overview' })).toBeVisible();

  const autoPauseCard = page.getByRole('region', { name: 'Automatic pause', exact: true });
  const idleCard = page.getByRole('region', { name: 'Idle threshold', exact: true });
  const measuredCard = page.getByRole('region', { name: 'Measured usage', exact: true });
  const retentionCard = page.getByRole('region', { name: 'Agent log retention', exact: true });

  // Open an unrelated draft to prove draft isolation across all cancellations.
  await retentionCard.getByRole('button', { name: 'Edit Agent log retention' }).click();
  const retentionInput = retentionCard.getByLabel('Agent log retention (days)');
  await retentionInput.fill('42');

  const limits = page.getByRole('link', { name: 'Sandbox limits' });
  const switches = page.getByRole('link', { name: 'Feature switches' });
  const service = page.getByRole('link', { name: 'Service configuration and spend' });
  await limits.press('Enter');
  await autoPauseCard.getByRole('button', { name: 'Edit Automatic pause' }).click();
  await idleCard.getByRole('button', { name: 'Edit Idle threshold' }).click();
  const cancelAutoPause = autoPauseCard.getByRole('button', { name: 'Cancel Automatic pause' });
  const cancelIdle = idleCard.getByRole('button', { name: 'Cancel Idle threshold' });
  for (const control of [cancelAutoPause, cancelIdle]) {
    await expect(control).toBeVisible();
    await expect(control).toHaveText('Cancel');
  }
  if (info.project.use.browserName === 'chromium') {
    const buttons = await buttonNamesInAXTree(page);
    expect(buttons).toContain('Cancel Automatic pause');
    expect(buttons).toContain('Cancel Idle threshold');
    expect(buttons).not.toContain('Cancel');
  }
  await cancelIdle.scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath('scalar-editors.png') });
  const minutes = idleCard.getByLabel('Pause after minutes');
  await minutes.fill('30');

  await switches.press('Enter');
  const editMeasured = measuredCard.getByRole('button', { name: 'Edit Measured usage' });
  await editMeasured.click();
  const cancelMeasured = measuredCard.getByRole('button', { name: 'Cancel Measured usage' });
  await expect(cancelMeasured).toHaveText('Cancel');
  if (info.project.use.browserName === 'chromium') {
    const buttons = await buttonNamesInAXTree(page);
    expect(buttons).toContain('Cancel Measured usage');
    expect(buttons).not.toContain('Cancel');
  }
  const measured = measuredCard.getByRole('checkbox', { name: 'Show measured usage' });
  await measured.click();
  await expect(measured).toBeChecked();

  await limits.press('Enter');
  await expect(minutes).toHaveValue('30');
  await minutes.press('Escape');
  const editIdle = idleCard.getByRole('button', { name: 'Edit Idle threshold' });
  await expectFocusedControl(editIdle);
  await expect(minutes).toHaveCount(0);
  await editIdle.click();
  await expect(minutes).toHaveValue('15');
  await cancelIdle.click();
  await expectFocusedControl(editIdle);
  const autoPause = autoPauseCard.getByRole('checkbox', { name: 'Enable auto pause' });
  await expect(autoPause).toBeChecked();
  await autoPause.click();
  await expect(autoPause).not.toBeChecked();
  await autoPause.press('Escape');
  const editAutoPause = autoPauseCard.getByRole('button', { name: 'Edit Automatic pause' });
  await expectFocusedControl(editAutoPause);
  await expect(autoPause).toHaveCount(0);
  await editAutoPause.press('Enter');
  await expect(autoPause).toBeChecked();
  await cancelAutoPause.click();
  await expectFocusedControl(editAutoPause);

  await switches.press('Enter');
  await expect(measured).toBeChecked();
  await cancelMeasured.click();
  await expectFocusedControl(editMeasured);
  await expect(measured).toHaveCount(0);
  await editMeasured.press('Enter');
  await expect(measured).not.toBeChecked();
  await measured.press('Escape');
  await expectFocusedControl(editMeasured);

  await service.press('Enter');
  await expect(retentionInput).toHaveValue('42');

  // Zero writes happened during cancellations; saving commits ONLY the unrelated retention draft.
  expect(writes).toHaveLength(0);
  await page.getByRole('button', { name: 'Save settings' }).click();
  await expect(page.getByText('Settings saved at revision 5.')).toBeVisible();
  expect(writes).toHaveLength(1);
  expect(writes[0]!.settings.retention.agent_log_days).toBe(42);
  expect(writes[0]!.settings.inactivity).toEqual({
    auto_pause_enabled: true,
    pause_after_seconds: 900,
  });
  expect(writes[0]!.settings.usage_reporting).toEqual({ measured_visible: false });
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.writes).toEqual([]);
});

test('LOCAL #3408 Numeric settings expose validity, a live description and keyboard recovery', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  const metrics = new LocalUsageMetrics();
  await boundary.route(page, baseURL!);
  await metrics.route(page);
  await metrics.session(page, ADMIN_CAPABILITIES);
  const { writes } = await routeSettings(page, initialStoredSettings());
  await page.goto('/operations?tab=settings&section=service-configuration');

  const save = page.getByRole('button', { name: 'Save settings' });
  for (const [title, label, max] of [
    ['Agent log retention', 'Agent log retention (days)', 4294967295],
    ['Sandboxes per user', 'Sandboxes per user', 65535],
    ['Visitor Sandboxes', 'Visitor Sandboxes', 65535],
    ['Visitor launches per day', 'Visitor launches per day', 4294967295],
  ] as const) {
    if (title === 'Sandboxes per user')
      await page.getByRole('link', { name: 'Sandbox limits' }).press('Enter');
    const card = page.getByRole('region', { name: title, exact: true });
    const edit = card.getByRole('button', { name: `Edit ${title}` });
    await edit.press('Enter');
    const input = card.getByRole('spinbutton', { name: label, exact: true });
    const original = await input.inputValue();
    const status = card.getByRole('status');
    await expect(status).toBeEmpty();
    await expect(status).toHaveAttribute('aria-live', 'polite');
    await input.fill('-1');
    expect(
      await input.evaluate((element: HTMLInputElement) => element.validity.rangeUnderflow),
    ).toBe(true);
    await expect(input).toHaveAttribute('aria-invalid', 'true');
    const error = `Enter a whole number from 0 to ${max}.`;
    await expect(input).toHaveAccessibleDescription(error);
    await expect(status).toMatchAriaSnapshot(`- status: ${error}`);
    await expect(input).toBeFocused();
    await expect(save).toBeDisabled();
    if (title === 'Agent log retention') {
      await status.scrollIntoViewIfNeeded();
      await page.screenshot({ path: info.outputPath('numeric-validation.png') });
    }

    await input.fill(original);
    expect(await input.evaluate((element: HTMLInputElement) => element.validity.valid)).toBe(true);
    await expect(input).toHaveAttribute('aria-invalid', 'false');
    await expect(input).not.toHaveAttribute('aria-describedby');
    await expect(status).toBeEmpty();
    await expect(save).toBeEnabled();
    await input.press('Escape');
    await expectFocusedControl(edit);
  }
  expect(writes).toEqual([]);
  expect(boundary.errors).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});
