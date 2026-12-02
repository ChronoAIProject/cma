import { expect } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { routeHistoryBot } from './bot-history.fixture';
import { test } from './screenshot-regression.fixture';
import { routePolicy, settleShell } from './shell-layout.fixture';

test('component catalogue', async ({ page, appearance, viewport, capture }) => {
  await page.goto(`/_dev/components?theme=${appearance}`);
  await expect(page.getByRole('heading', { name: 'Component catalogue', level: 1 })).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  const lastIcon = page
    .getByRole('region', { name: 'Icons', exact: true })
    .getByRole('listitem')
    .last();
  await lastIcon.scrollIntoViewIfNeeded();
  await expect(lastIcon).toBeInViewport({ ratio: 1 });
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(viewport!.height);
  await page.evaluate(() => window.scrollTo(0, 0));
  const { width, height, contentWidth, contentHeight } = await page
    .getByRole('main')
    .evaluate((main) => ({
      width: document.documentElement.scrollWidth,
      height: document.documentElement.scrollHeight,
      contentWidth: main.scrollWidth,
      contentHeight: main.scrollHeight,
    }));
  expect(width).toBe(viewport!.width);
  expect(contentWidth).toBe(width);
  expect(height).toBeGreaterThanOrEqual(contentHeight);
  await capture('component-catalogue', { fullPage: true, audit: false });
});

test('Home and navigation', async ({ page, baseURL, viewport, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await routePolicy(page);
  await page.goto('/');
  await expect(page.getByLabel('Your task', { exact: true })).toBeVisible();
  const width = viewport!.width;
  await settleShell(page, width, width === 390 ? 0 : 264);
  if (width === 390) {
    await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
    const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
    await expect(drawer).toBeVisible();
    await expect(drawer.getByRole('link', { name: 'CMA home', exact: true })).toBeFocused();
  } else {
    const resize = page.getByRole('separator', { name: 'Resize navigation' });
    await resize.focus();
    await expect(resize).toBeFocused();
  }
  await capture('home-navigation');
});

test('Agent conversation', async ({ page, capture }) => {
  await page.goto('/agents/agt_contract');
  await expect(page.getByText('It passes locally.', { exact: false })).toBeInViewport();
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeInViewport();
  await capture('agent-conversation');
});

test('Consumers connection picker', async ({ page, baseURL, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await routeHistoryBot(page);
  await page.goto('/bots');
  await page
    .getByRole('region', { name: 'Consumer workspace', exact: true })
    .getByRole('button', { name: 'New consumer', exact: true })
    .click();
  const wizard = page.getByRole('region', { name: 'New consumer', exact: true });
  await wizard.getByLabel('Consumer name', { exact: true }).fill('History consumer');
  await wizard
    .getByRole('button', { name: 'Event Gateway connection', exact: true })
    .press('Enter');
  const popup = page.locator('.picker__popup');
  const option = popup.getByRole('option', { name: 'Research channel', exact: true });
  await expect(option).toBeInViewport({ ratio: 1 });
  await expect(popup).not.toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await expect(popup).toHaveCSS('border-top-width', '1px');
  await expect(option).toHaveCSS('min-height', '40px');
  await capture('consumer-connection');
});

test('Organization Agents viewer inventory', async ({ page, baseURL, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/api/v1/organizations', (route) =>
    route.fulfill({ json: { items: [{ id: 'org', role: 'viewer', display_name: 'Research' }] } }),
  );
  await page.route('**/api/v1/agents/provenance?**', (route) =>
    route.fulfill({
      json: {
        items: [
          { agent_id: 'agt_shared', title: 'Project review', status: 'ready' },
          { agent_id: 'agt_shared_retained', title: 'Retained investigation', status: 'deleted' },
        ].map((agent) => ({
          ...agent,
          created_at: localTime,
          updated_at: localTime,
          creation_origin: 'manual',
        })),
      },
    }),
  );
  await page.goto('/organizations/org/agents');
  await expect(page.locator('.agent-inventory__scope')).toHaveText(
    'Research (Organization) · Organization viewer',
  );
  const inventory = page.getByRole('list', { name: 'Agents in this scope' });
  await expect(inventory.getByRole('link', { name: 'Project review', exact: true })).toBeVisible();
  await expect(
    inventory.getByRole('link', { name: 'Retained investigation', exact: true }),
  ).toBeVisible();
  await capture('organization-agents-viewer');
});
