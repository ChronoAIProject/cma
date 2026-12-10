import { expect, test, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

const baseline = ['chrono-llm-public', 'ornn-api'];
const longServiceId = 'svc-enterprise-unbroken-identifier-with-very-long-slug-0123456789';
const longServiceName =
  'EnterpriseAnalyticsAndObservabilityIntegrationServiceWithAVeryLongUnspacedName_0123456789';
const longServiceDescription =
  'https://internal-very-long-unbroken-service-endpoint.example.invalid/v1/sandboxes/access/scopes/authorization';

const catalog = [
  {
    id: 'api-github',
    catalog_id: 'catalog-github',
    name: 'GitHub',
    description: 'Source control and pull request automation',
    detail_url: 'https://catalog.example.test/services/catalog-github',
  },
  {
    id: longServiceId,
    catalog_id: 'catalog-enterprise-analytics',
    name: longServiceName,
    description: longServiceDescription,
  },
];

async function mountPausedSandbox(
  page: Page,
  baseURL: string,
  options: { missingLongConnection?: () => boolean } = {},
) {
  const boundary = new LocalStartup();
  boundary.sandbox = {
    ...boundary.sandbox,
    status: 'paused',
    nyxid_services: baseline,
  };
  boundary.agent = {
    ...boundary.agent,
    status: 'paused',
    sandbox: { ...boundary.agent.sandbox, status: 'paused' },
    reach: baseline,
  };
  await boundary.route(page, baseURL);
  await page.route('**/api/v1/profile-authoring/services', (route) =>
    route.fulfill({ json: catalog }),
  );
  await page.route('**/auth/connections/check', (route) => {
    const body = route.request().postDataJSON() as {
      target?: { type?: string; services?: string[] };
    };
    const needsLong =
      options.missingLongConnection?.() === true &&
      body.target?.type === 'agent_service_access' &&
      body.target.services?.includes(longServiceId) === true;
    return route.fulfill({
      json: {
        owner: 'local-owner',
        ready: !needsLong,
        checked_at: localTime,
        services: needsLong
          ? [
              {
                service: longServiceId,
                display_name: longServiceName,
                kind: 'nyxid',
                state: 'missing',
                connection_mode: 'hosted',
              },
            ]
          : [],
      },
    });
  });
  const writes: { key?: string; body: unknown }[] = [];
  await page.route('**/api/agent-manager/v1/agents/agt_contract/service-access', (route) => {
    expect(route.request().method()).toBe('PUT');
    const body = route.request().postDataJSON() as { services: string[] };
    writes.push({ key: route.request().headers()['idempotency-key'], body });
    return route.fulfill({
      json: {
        id: 'scope-mobile-1',
        agent_id: boundary.agent.id,
        status: 'succeeded',
        services: body.services,
        reason: 'Owner revised scope.',
      },
    });
  });
  return { boundary, writes };
}

async function assertAccessFits375(page: Page) {
  const metrics = await page.evaluate(() => {
    const vw = window.innerWidth;
    const rect = (el: Element | null) => {
      if (el === null) return null;
      const r = el.getBoundingClientRect();
      return {
        left: +r.left.toFixed(2),
        right: +r.right.toFixed(2),
        width: +r.width.toFixed(2),
        clientWidth: (el as HTMLElement).clientWidth,
        scrollWidth: (el as HTMLElement).scrollWidth,
      };
    };
    const frame = document.querySelector('.frame');
    const center = document.querySelector('.frame__center');
    const sandboxPage = document.querySelector('.sandbox-page');
    const accessBand = document.querySelector('section[aria-label="Authorized tools"]');
    const fieldset = document.querySelector('fieldset.agent-settings-scopes');
    const searchInput = accessBand?.querySelector('input.input__control') ?? null;
    const searchWrap = searchInput?.closest('.input') ?? null;
    const serviceList = accessBand?.querySelector('.profile-service-list') ?? null;
    const rows = [...(accessBand?.querySelectorAll('.profile-service-list > li') ?? [])].map(rect);
    const saveButton =
      [...(accessBand?.querySelectorAll('button') ?? [])].find((button) =>
        /Save scope/i.test(button.textContent ?? ''),
      ) ?? null;
    return {
      vw,
      docClientWidth: document.documentElement.clientWidth,
      docScrollWidth: document.documentElement.scrollWidth,
      frameGridColumns: frame ? getComputedStyle(frame).gridTemplateColumns : null,
      frame: rect(frame),
      center: rect(center),
      sandboxPage: rect(sandboxPage),
      accessBand: rect(accessBand),
      fieldset: rect(fieldset),
      searchWrap: rect(searchWrap),
      searchInput: rect(searchInput),
      serviceList: rect(serviceList),
      saveButton: rect(saveButton),
      rows,
    };
  });

  expect(metrics.vw).toBe(375);
  expect(metrics.docClientWidth).toBe(375);
  expect(metrics.docScrollWidth).toBeLessThanOrEqual(375);
  expect(metrics.frameGridColumns).toBe('0px 375px 0px');
  expect(metrics.frame?.clientWidth).toBe(375);
  expect(metrics.frame?.scrollWidth).toBeLessThanOrEqual(375);
  expect(metrics.center?.left).toBe(0);
  expect(metrics.center?.right).toBeLessThanOrEqual(375);
  expect(metrics.sandboxPage?.scrollWidth).toBeLessThanOrEqual(
    metrics.sandboxPage?.clientWidth ?? 0,
  );

  for (const box of [
    metrics.accessBand,
    metrics.fieldset,
    metrics.searchWrap,
    metrics.searchInput,
    metrics.serviceList,
    metrics.saveButton,
    ...metrics.rows,
  ]) {
    expect(box).not.toBeNull();
    expect(box!.left).toBeGreaterThanOrEqual(0);
    expect(box!.right).toBeLessThanOrEqual(375);
  }
}

test('LOCAL paused Sandbox Access tab fits 375x812 on direct load and preserves scope authorization', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 375, height: 812 });
  let missingLong = true;
  const { boundary, writes } = await mountPausedSandbox(page, baseURL!, {
    missingLongConnection: () => missingLong,
  });

  await page.goto('/sandboxes/sbx_route?tab=access');
  await page.getByText('Add or remove tools', { exact: true }).click();
  const access = page.getByRole('region', { name: 'Authorized tools' });
  const services = access.getByRole('list', { name: 'Services', exact: true });
  await expect(
    access.getByText('The Sandbox is paused. Saved access will be applied when you resume it.'),
  ).toBeVisible();
  const search = access.getByRole('textbox', { name: 'Search services' });
  await expect(search).toBeEnabled();
  await expect(services.getByRole('checkbox', { name: new RegExp(longServiceName) })).toHaveCount(
    0,
  );

  await assertAccessFits375(page);

  // Searching services filters rows without introducing horizontal overflow.
  await search.fill('EnterpriseAnalytics');
  await expect(access.getByText('1 service matches your search', { exact: true })).toBeVisible();
  await expect(services.getByRole('checkbox', { name: new RegExp(longServiceName) })).toBeVisible();
  await expect(services.getByRole('checkbox', { name: /GitHub/ })).toHaveCount(0);
  await assertAccessFits375(page);

  // Selecting a long service name with missing connection wraps cleanly and keeps Save gated.
  await access.getByRole('checkbox', { name: new RegExp(longServiceName) }).check();
  await search.fill('');
  await expect(services.getByRole('checkbox', { name: new RegExp(longServiceName) })).toBeChecked();
  await expect(access.getByText(`Verify connections for ${longServiceName}`)).toBeVisible();
  await expect(access.getByRole('button', { name: 'Save scope' })).toBeDisabled();
  await assertAccessFits375(page);

  missingLong = false;
  await access.getByRole('button', { name: 'Check connections again' }).click();
  await expect(access.getByRole('button', { name: 'Save scope' })).toBeEnabled();
  await access.getByRole('button', { name: 'Save scope' }).click();
  await expect(access.getByText('Agent key updated. Your Agent has been notified.')).toBeVisible();
  expect(writes).toHaveLength(1);
  expect(writes[0]?.body).toEqual({
    services: [...baseline, longServiceId],
    expected_services: baseline,
  });
  expect(writes[0]?.key).toBeTruthy();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL paused Sandbox Access tab stays within 375x812 immediately across desktop-to-mobile resize cycles', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  const { boundary } = await mountPausedSandbox(page, baseURL!);

  await page.goto('/sandboxes/sbx_route');
  await page.getByRole('tab', { name: 'Tools & Skills' }).click();
  await page.getByText('Add or remove tools', { exact: true }).click();
  const access = page.getByRole('region', { name: 'Authorized tools' });
  const services = access.getByRole('list', { name: 'Services', exact: true });
  const search = access.getByRole('textbox', { name: 'Search services' });
  const github = access.getByRole('checkbox', { name: /GitHub/ });
  await expect(search).toBeEnabled();
  await expect(github).toHaveCount(0);

  for (let cycle = 0; cycle < 2; cycle += 1) {
    await page.setViewportSize({ width: 375, height: 812 });
    // Wait one animation frame so window.resize runs; a 300ms grid transition
    // would still be mid-flight at ~16ms, +60ms and +150ms and fail here.
    await page.evaluate(
      () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
    );
    for (const delay of [0, 60, 150]) {
      if (delay > 0) await page.waitForTimeout(delay);
      await assertAccessFits375(page);
    }

    if (cycle === 0) {
      await search.fill('GitHub');
      await expect(
        access.getByText('1 service matches your search', { exact: true }),
      ).toBeVisible();
      await expect(
        services.getByRole('checkbox', { name: new RegExp(longServiceName) }),
      ).toHaveCount(0);
      await github.check();
      await expect(access.getByRole('button', { name: 'Save scope' })).toBeEnabled();
      await search.fill('');
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.evaluate(
        () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
      );
      await expect(github).toBeChecked();
    }
  }

  await expect(github).toBeChecked();
  await expect(access.getByRole('button', { name: 'Save scope' })).toBeEnabled();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
