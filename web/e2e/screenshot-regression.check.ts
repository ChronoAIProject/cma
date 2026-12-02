import { expect, test } from '@playwright/test';

test.beforeEach(async ({ page, colorScheme, baseURL }, { config }) => {
  const githubLinux = process.platform === 'linux' && process.env.GITHUB_ACTIONS === 'true';
  const event = process.env.GITHUB_EVENT_NAME;
  const updatesAllowed =
    githubLinux &&
    ((event === 'pull_request' && config.updateSnapshots === 'missing') ||
      (event === 'workflow_dispatch' && config.updateSnapshots === 'all'));
  if (config.updateSnapshots !== 'none' && !updatesAllowed) {
    throw new Error('Generate missing baselines in PR CI or update baselines in manual CI.');
  }
  if (colorScheme !== 'light' && colorScheme !== 'dark') {
    throw new Error('Screenshot projects require a fixed light or dark color scheme.');
  }
  // Fixtures are self-contained. Keep third-party requests out of the capture.
  await page.route('**/*', (route) =>
    new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort(),
  );
  await page.clock.setFixedTime(new Date('2026-10-29T02:00:00Z'));
  await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), colorScheme);
});

test('component catalogue', async ({ page, colorScheme }) => {
  await page.goto(`/_dev/components?theme=${colorScheme}`);
  await expect(page.getByRole('heading', { name: 'Component catalogue', level: 1 })).toBeVisible();
  await expect(page.locator('html')).toHaveCSS('color-scheme', colorScheme ?? 'light');
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  await expect(page).toHaveScreenshot('component-catalogue.png', { fullPage: true });
});

test('Agent conversation', async ({ page }) => {
  await page.goto('/agents/agt_contract');
  await expect(
    page.getByText('Add a test for an empty channel list.', { exact: true }),
  ).toBeVisible();
  await expect(page.getByText('It passes locally.', { exact: false })).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  await expect(page).toHaveScreenshot('agent-conversation.png');
});

test('Event Gateway', async ({ page }) => {
  await page.goto('/event-gateway');
  await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
  // The channel list is inside a closed navigation drawer on mobile.
  await expect(page.getByText('Team workspace', { exact: true })).toBeAttached();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  await expect(page).toHaveScreenshot('event-gateway.png');
});
