import { expect, type Page } from '@playwright/test';
import { SIDEBAR_DEFAULT } from '../src/shell/columns';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { routeHistoryBot } from './bot-history.fixture';
import { test } from './screenshot-regression.fixture';
import { routePolicy, settleShell } from './shell-layout.fixture';

test('component catalogue', async ({ page, appearance, viewport, capture }) => {
  await page.goto(`/_dev/components?theme=${appearance}`);
  await expect(page.getByRole('heading', { name: 'Component catalogue', level: 1 })).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  const main = page.getByRole('main');
  const sectionNames = await main
    .getByRole('navigation', { name: 'Components' })
    .getByRole('link')
    .allTextContents();
  await expect(main.locator(':scope > section > h2')).toHaveText(sectionNames);
  const lastIcon = page
    .getByRole('region', { name: 'Icons', exact: true })
    .getByRole('listitem')
    .last();
  await lastIcon.scrollIntoViewIfNeeded();
  await expect(lastIcon).toBeInViewport({ ratio: 1 });
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(viewport!.height);
  await page.evaluate(() => window.scrollTo(0, 0));
  const { width, height, contentWidth, contentHeight } = await main.evaluate((element) => ({
    width: document.documentElement.scrollWidth,
    height: document.documentElement.scrollHeight,
    contentWidth: element.scrollWidth,
    contentHeight: element.scrollHeight,
  }));
  expect(width).toBe(viewport!.width);
  expect(contentWidth).toBe(width);
  expect(height).toBeGreaterThanOrEqual(contentHeight);
  const fullPageOptions = {
    fullPage: true,
    animations: 'disabled',
    caret: 'hide',
    scale: 'css',
  } as const;
  let original = await page.screenshot(fullPageOptions);
  await expect
    .poll(async () => {
      const next = await page.screenshot(fullPageOptions);
      const stable = next.equals(original);
      original = next;
      return stable;
    })
    .toBe(true);
  await expect(lastIcon).not.toBeInViewport();
  const originalStyle = await lastIcon.evaluate((icon) => {
    const previous = icon.style.backgroundColor;
    icon.style.backgroundColor = 'magenta';
    return previous;
  });
  try {
    expect((await page.screenshot(fullPageOptions)).equals(original)).toBe(false);
  } finally {
    await lastIcon.evaluate(
      (icon, previous) => (icon.style.backgroundColor = previous),
      originalStyle,
    );
  }
  await capture('component-catalogue', { fullPage: true, audit: false });
});

test('Home and navigation', async ({ page, baseURL, viewport, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await routePolicy(page);
  await page.goto('/');
  await expect(page.getByLabel('Your task', { exact: true })).toBeVisible();
  // The launcher is lazy-loaded, so let the initial module requests settle before checking it.
  await page.waitForLoadState('networkidle');
  await expect(page.getByRole('button', { name: /open tanstack query devtools/i })).toHaveCount(0);
  const width = viewport!.width;
  await settleShell(page, width, width === 390 ? 0 : SIDEBAR_DEFAULT);
  if (width === 390) {
    await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
    const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
    await expect(drawer).toBeVisible();
    await expect(drawer.getByRole('link', { name: 'CMA home', exact: true })).toBeFocused();
    const entry = drawer.getByRole('button', { name: 'New agent', exact: true });
    await expect(entry).toBeInViewport({ ratio: 1 });
    await expect(page.locator('button[aria-label="New agent"]:visible')).toHaveCount(1);
  } else {
    const resize = page.getByRole('separator', { name: 'Resize navigation' });
    await resize.focus();
    await expect(resize).toBeFocused();
  }
  await capture('home-navigation');
});

test('Signed-out landing', async ({ page, baseURL, viewport, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      status: 401,
      json: {
        authenticated: false,
        legal_terms: {
          version: 'fixture-v1',
          terms_url: 'https://legal.example.test/terms',
          privacy_url: 'https://legal.example.test/privacy',
        },
      },
    }),
  );
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Cloud Agents' })).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  const landing = page.locator('.sign-in-landing');
  await landing
    .locator('img')
    .evaluateAll((images) =>
      Promise.all(images.map((image) => (image as HTMLImageElement).decode())),
    );
  // The landing scrolls inside the application shell. Expose its full content
  // at the same width so the capture includes the stage cards and footer.
  await page.setViewportSize({
    width: viewport!.width,
    height: await landing.evaluate((element) => element.scrollHeight + 1),
  });
  await capture('signed-out-landing');
});

test('Agent conversation', async ({ page, capture }) => {
  await page.goto('/agents/agt_contract');
  await prepareAgentConversation(page);
  await capture('agent-conversation');
});

test('Agent conversation capture restores the mobile conversation from an open Computer', async ({
  page,
  viewport,
}) => {
  test.skip(viewport?.width !== 390, 'The mobile Computer overlays the conversation');
  await page.goto('/agents/agt_contract');
  await page.getByRole('button', { name: 'Show Agent files', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Close computer', exact: true })).toBeVisible();
  await prepareAgentConversation(page);
});

async function prepareAgentConversation(page: Page) {
  const response = page.getByText('It passes locally.', { exact: false });
  await expect(response).toBeAttached();
  const close = page.getByRole('button', { name: 'Close computer', exact: true });
  if (await close.isVisible()) await close.click();
  await expect(close).toBeHidden();
  await expect(response).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeInViewport({
    ratio: 1,
  });
}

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
