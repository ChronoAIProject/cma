import { expect } from '@playwright/test';
import { configSnapshot } from '../src/api-client/tests/effective-config.fixture';
import { initialStoredSettings } from './operations-a11y-copy.fixture';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { observeActivityShifts } from './turn-activity-layout';

const longSetting = 'EXAMPLE_FEATURE_BUNDLE_STARTUP_SETTING_WITH_A_LONG_NAME';

test('keeps the legacy startup snapshot stable while stored settings load', async ({
  page,
  baseURL,
}) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['configure_platform']);
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  let snapshotReads = 0;
  await page.route('**/api/v1/admin/settings', async (route) => {
    await pending;
    return route.fulfill({ json: initialStoredSettings() });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({ json: { metering_enabled: false, settings_revision: 1 } }),
  );
  await page.route('**/api/v1/admin/effective-config', (route) => {
    snapshotReads++;
    return route.fulfill({ json: configSnapshot('agent-manager') });
  });
  const snapshot = page.getByRole('region', { name: 'Effective configuration' });
  await page.goto('/operations?tab=effective_config');
  const checkShifts = await observeActivityShifts(page);
  try {
    await expect(page.getByRole('status', { name: 'Loading settings' })).toBeVisible();
    // Fetch the independent snapshot in parallel, without flashing it above the incoming editor.
    await expect.poll(() => snapshotReads).toBe(1);
    await expect(snapshot).toBeHidden();
  } finally {
    release();
  }
  await expect(
    page.getByRole('heading', { name: 'Service Configuration and Spend' }),
  ).toBeVisible();
  await expect(snapshot.getByRole('table', { name: 'Agent Manager settings' })).toBeVisible();
  await checkShifts();
  expect(snapshotReads).toBe(1);
});

test('reads available startup configuration and preserves focus through a refusal', async ({
  page,
  baseURL,
}, info) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['configure_platform']);
  let missingSnapshotReads = 0;
  await page.route('**/api/v1/admin/effective-config', (route) => {
    missingSnapshotReads++;
    return route.fulfill({ status: 404 });
  });
  let refuse = false;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const gateway = '/api/event-gateway/v1/admin/effective-config';
  await page.route('**' + gateway, async (route) => {
    expect(route.request().method()).toBe('GET');
    if (!refuse) {
      const snapshot = configSnapshot();
      snapshot.settings[1]!.name = longSetting;
      snapshot.settings.push(
        ...Array.from({ length: 20 }, (_, index) => ({
          ...snapshot.settings[0]!,
          name: `EXAMPLE_SETTING_${index}`,
        })),
      );
      return route.fulfill({ json: snapshot });
    }
    await pending;
    return route.fulfill({ status: 403, json: { status: 403, detail: 'Refused' } });
  });

  await page.goto('/operations?tab=effective_config');
  const panel = page.getByRole('region', { name: 'Effective configuration' });
  const status = panel.getByRole('status');
  await expect(status).toHaveText(
    'Agent Manager startup snapshot is not available on this server.',
  );
  await expect(panel.getByRole('alert')).toHaveCount(0);
  const refresh = panel.getByRole('button', { name: 'Refresh snapshot' });
  await expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await page.evaluate(() =>
    document.dispatchEvent(new Event('visibilitychange', { bubbles: true })),
  );
  await expect(status).toContainText('not available on this server');
  await expect(
    panel.getByText('Current runtime settings can differ.', { exact: false }),
  ).toBeVisible();

  const picker = panel.getByRole('button', { name: 'Configuration service' });
  await picker.focus();
  await picker.press('Enter');
  await page.getByRole('option', { name: 'Event Gateway' }).press('Enter');
  const table = panel.getByRole('table', { name: 'Event Gateway settings' });
  await expect(table.getByText('Standalone override')).toBeVisible();
  await expect(table.getByText('9007199254740993')).toBeVisible();
  await expect(table.getByText('[REDACTED]')).toBeVisible();
  await expect(picker).toBeFocused();
  expect(missingSnapshotReads).toBe(1);
  const scrollRegion = panel.getByRole('region', { name: 'Event Gateway settings' });
  await scrollRegion.focus();
  await expect(scrollRegion).toBeFocused();
  for (const [name, value, source] of [
    [longSetting, '9007199254740993', 'Standalone override'],
    ['EXAMPLE_TOKEN', '[REDACTED]', 'Environment'],
  ] as const) {
    const row = table.getByRole('row').filter({ hasText: name });
    await row.scrollIntoViewIfNeeded();
    const bounds = (await scrollRegion.boundingBox())!;
    for (const text of [name, value, source]) {
      const field = row.getByText(text, { exact: true });
      await expect(field).toBeInViewport();
      const box = (await field.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(bounds.x);
      expect(box.x + box.width).toBeLessThanOrEqual(bounds.x + bounds.width);
    }
  }
  await page.screenshot({ path: info.outputPath('startup-snapshot.png') });

  const offset = await scrollRegion.evaluate((region) => {
    region.scrollTop = region.scrollHeight;
    return region.scrollTop;
  });
  expect(offset).toBeGreaterThan(0);
  refuse = true;
  await refresh.focus();
  await refresh.press('Enter');
  await expect(status).toHaveText('Reading Event Gateway startup configuration…');
  await expect(table).toBeVisible();
  expect(await scrollRegion.evaluate((region) => region.scrollTop)).toBe(offset);
  await expect(refresh).toHaveAttribute('aria-disabled', 'true');
  await expect(refresh).toBeFocused();
  release();
  await expect(status).toContainText('does not have permission');
  await expect(table).toHaveCount(0);
  await expect(refresh).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(picker).toBeFocused();
});

test('hides effective configuration from operators without settings capability', async ({
  page,
  baseURL,
}) => {
  const startup = new LocalStartup();
  await startup.route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['read_activity_log']);
  await page.route('**/api/v1/admin/activity?**', (route) =>
    route.fulfill({ json: { items: [], next: null } }),
  );
  let snapshotRequests = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname.endsWith('/admin/effective-config')) snapshotRequests++;
  });
  await page.goto('/operations?tab=effective_config');
  await expect(page.getByRole('region', { name: 'Operator activity' })).toBeVisible();
  await expect(page.getByRole('tablist', { name: 'Operations views' })).toHaveCount(0);
  await expect(page.getByRole('tab', { name: 'Platform settings' })).toHaveCount(0);
  await expect(page.getByText('No records to show in the retained history.')).toBeVisible();
  expect(snapshotRequests).toBe(0);
});

test('section links expose the current page, preserve history and separate deployment values from controls', async ({
  page,
  baseURL,
}, info) => {
  await new LocalStartup().route(page, baseURL!);
  await new LocalUsageMetrics().session(page, ['configure_platform']);
  await page.route('**/api/v1/admin/effective-config', (route) =>
    route.fulfill({ json: configSnapshot('agent-manager') }),
  );
  await page.route('**/api/v1/admin/settings/runtime-switches', (route) => {
    expect(route.request().method()).toBe('GET');
    return route.fulfill({ json: recorded('runtime-switches.json', 'runtime-switch-environment') });
  });
  await page.route('**/api/v1/admin/settings', (route) => {
    expect(route.request().method()).toBe('GET');
    return route.fulfill({ json: initialStoredSettings() });
  });
  await page.route('**/api/v1/admin/spend', (route) =>
    route.fulfill({
      json: { metering_enabled: false, settings_revision: 1 },
    }),
  );
  await page.goto('/operations?tab=settings#setting-visitor_launches');
  const strip = page.getByRole('tablist', { name: 'Operations views' });
  for (const side of ['top', 'right', 'left'])
    await expect(strip).toHaveCSS(`border-${side}-width`, '0px');
  await expect(strip).toHaveCSS('border-bottom-width', '1px');
  await expect(strip.getByRole('tab', { selected: true })).toHaveCSS('border-bottom-width', '2px');
  const nav = page.getByRole('navigation', { name: 'Platform settings sections' });
  const picker = page.getByRole('button', { name: 'Find a setting or section' });
  const compact = page.viewportSize()!.width < 1024;
  const expectSection = async (name: string) => {
    if (compact) {
      await expect(picker).toHaveText(name);
    } else {
      await expect(nav.getByRole('link', { name, exact: true })).toHaveAttribute(
        'aria-current',
        'page',
      );
      await expect(nav.locator('a[aria-current="page"]')).toHaveCount(1);
    }
  };
  const pickSection = async (name: string) => {
    await picker.press('Enter');
    const search = page.getByRole('textbox', { name: 'Search find a setting or section' });
    await expect(search).toBeFocused();
    await expect(page.getByRole('option', { selected: true })).toHaveAccessibleName(
      await picker.innerText(),
    );
    await expect(page.getByRole('option', { name: 'Visitor Launches per Day' })).toBeVisible();
    await search.fill(name);
    await expect(page.getByRole('option')).toHaveAccessibleName(name);
    await search.press('ArrowDown');
    await search.press('Enter');
    await expect(picker).toBeFocused();
  };
  await expectSection('Sandbox Limits');
  await expect(page.getByRole('region', { name: 'Visitor launches per day' })).toBeVisible();
  const sectionLabel = await (
    compact ? picker : nav.getByRole('link', { name: 'Sandbox Limits' })
  ).innerText();
  const content = page.getByRole('region', { name: sectionLabel, exact: true });
  await expect(content.getByRole('heading', { level: 2 })).toHaveText(sectionLabel);
  const railBox = (await (compact ? picker : nav).boundingBox())!;
  const contentBox = (await content.boundingBox())!;
  if (compact) {
    await expect(nav).toBeHidden();
    expect(railBox.y + railBox.height).toBeLessThanOrEqual(contentBox.y + 1);
    await pickSection('Feature Switches');
  } else {
    await expect(picker).toBeHidden();
    expect(railBox.x + railBox.width).toBeLessThanOrEqual(contentBox.x + 1);
    await expect(nav).toMatchAriaSnapshot(`
      - navigation "Platform settings sections":
        - list:
          - listitem:
            - link "Warm Pools"
          - listitem:
            - link "Sandbox Limits"
            - list "Sandbox Limits":
              - listitem:
                - link "Automatic Pause"
              - listitem:
                - link "Idle Threshold"
              - listitem:
                - link "Sandboxes per User"
              - listitem:
                - link "Visitor Sandboxes"
              - listitem:
                - link "Visitor Launches per Day"
          - listitem:
            - link "Feature Switches"
          - listitem:
            - link "Service Configuration and Spend"
    `);
    const switches = nav.getByRole('link', { name: 'Feature Switches' });
    await nav.getByRole('link', { name: 'Sandbox Limits' }).focus();
    for (const child of await nav
      .getByRole('list', { name: 'Sandbox Limits' })
      .getByRole('link')
      .all()) {
      await page.keyboard.press('Tab');
      await expect(child).toBeFocused();
    }
    await page.keyboard.press('Tab');
    await expect(switches).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(switches).toBeFocused();
  }
  await expectSection('Feature Switches');
  await expect(page).toHaveURL(/tab=settings&section=feature-switches$/);
  const runtimeTable = page.getByRole('table', { name: 'Runtime switch values' });
  await expect(runtimeTable.getByRole('row')).toHaveCount(11);
  await expect(
    runtimeTable.getByRole('row', { name: /CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED/ }),
  ).toContainText('Enabled');
  await expect(runtimeTable.getByRole('checkbox')).toHaveCount(0);
  await expect(page.getByText(/Read-only.*Environment/)).toBeVisible();
  await expect(page.getByRole('region', { name: 'Measured usage', exact: true })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Marketplace', exact: true })).toBeVisible();
  await expect(page.getByRole('rowheader', { name: 'EXAMPLE_FLAG' })).toHaveCount(0);
  const service = 'Service Configuration and Spend';
  if (compact) await pickSection(service);
  else await nav.getByRole('link', { name: service }).click();
  await expectSection(service);
  const snapshot = page.getByRole('table', { name: 'Agent Manager settings' });
  await expect(snapshot.getByRole('row', { name: 'EXAMPLE_FLAG false Default' })).toBeVisible();
  await expect(snapshot.getByRole('row', { name: /EXAMPLE_TOKEN/ })).toContainText('[REDACTED]');
  await page.goBack();
  await expectSection('Feature Switches');
  await page.goBack();
  await expectSection('Sandbox Limits');
  await page.goForward();
  await expectSection('Feature Switches');
  await page.reload();
  await expectSection('Feature Switches');
  await page.screenshot({
    path: info.outputPath('platform-settings-sections.png'),
    fullPage: true,
  });
});
