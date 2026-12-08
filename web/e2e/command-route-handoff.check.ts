import { expect, test } from '@playwright/test';
import { gatewaySession, channelCapabilities } from '../build/fixtures/eventGateway';
import { LocalStartup } from './agent-startup-fixtures';

for (const motion of ['no-preference', 'reduce'] as const) {
  for (const dismissal of ['Escape', 'backdrop', 'appearance'] as const) {
    test(`LOCAL ordinary command dismissal preserves shared motion (${dismissal}, ${motion})`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalStartup();
      await fixture.route(page, baseURL!);
      await page.emulateMedia({ reducedMotion: motion });
      await page.addInitScript(() => localStorage.setItem('cma:appearance', 'dark'));
      await page.goto('/docs');
      await expect(page.getByRole('heading', { name: 'Docs', exact: true })).toBeVisible();
      // Retain the real exit animation so immediate teardown cannot pass by timing luck.
      await page.addStyleTag({
        content:
          '@media (prefers-reduced-motion: no-preference) { .react-aria-ModalOverlay[data-exiting] { animation-duration: 60s !important; } }',
      });
      const opener = page.getByRole('button', { name: 'Search', exact: true });
      await opener.press('Enter');
      const field = page.getByRole('combobox', { name: 'Search commands' });
      const overlay = page.locator('.react-aria-ModalOverlay');
      await expect(field).toBeFocused();
      await expect(overlay).not.toHaveAttribute('data-entering');
      await field.fill(dismissal === 'appearance' ? 'Appearance: Light' : 'Gateway');
      if (dismissal === 'Escape') await field.press('Escape');
      else if (dismissal === 'backdrop') await page.mouse.click(4, 4);
      else {
        await field.press('Enter');
        await expect(page.locator('html')).toHaveCSS('color-scheme', 'light');
      }
      await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
      await expect(page).toHaveURL('/docs');
      if (motion === 'no-preference') {
        await expect(overlay).toHaveCount(1);
        await expect(overlay).toHaveAttribute('data-exiting');
        await expect(overlay).toHaveAttribute('inert');
        await expect(overlay).toHaveAttribute('aria-hidden', 'true');
        await expect(overlay).toHaveCSS('pointer-events', 'none');
        await page.keyboard.press('Control+k');
        await expect(field).toBeFocused();
        await expect(field).toHaveValue('');
        await expect(overlay).not.toHaveAttribute('data-exiting');
        await expect(overlay).not.toHaveAttribute('data-entering');
        await field.press('Escape');
        await expect(overlay).toHaveAttribute('data-exiting');
        await overlay.evaluate((element) => {
          for (const animation of element.getAnimations()) animation.finish();
        });
      }
      await expect(overlay).toHaveCount(0);
      await expect(opener).toBeFocused();
      expect(fixture.writes).toEqual([]);
      expect(fixture.unexpected).toEqual([]);
      expect(fixture.errors).toEqual([]);
    });
  }
}

for (const activation of ['keyboard', 'pointer'] as const) {
  test(`LOCAL route commands release focus without waiting for exit motion (${activation})`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalStartup();
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/documents?*', (route) =>
      route.fulfill({ json: { items: [], next: null } }),
    );
    await page.goto('/docs');
    await expect(page.getByRole('heading', { name: 'Docs', exact: true })).toBeVisible();
    // Hold exit motion to prove it cannot gate the route command. This
    // must not delay a selected command.
    await page.addStyleTag({
      content: '.react-aria-ModalOverlay[data-exiting] { animation-duration: 60s !important; }',
    });
    await page.keyboard.press('Control+k');
    const field = page.getByRole('combobox', { name: 'Search commands' });
    await expect(field).toBeFocused();
    await field.fill('Artifacts');
    if (activation === 'keyboard') await field.press('Enter');
    else await page.getByRole('option', { name: /Artifacts/ }).click();
    await expect(page).toHaveURL('/artifacts', { timeout: 1500 });
    await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
    await expect(page.getByRole('heading', { name: 'Artifacts', exact: true })).toBeFocused();
    await page.goBack();
    await expect(page.getByRole('heading', { name: 'Docs', exact: true })).toBeFocused();
    // A prior immediate handoff must not suppress a later ordinary dismissal.
    await page.keyboard.press('Control+k');
    await expect(field).toBeFocused();
    const overlay = page.locator('.react-aria-ModalOverlay');
    await expect(overlay).not.toHaveAttribute('data-entering');
    await field.press('Escape');
    await expect(overlay).toHaveAttribute('data-exiting');
    await expect(overlay).toHaveAttribute('inert');
    await overlay.evaluate((element) => {
      for (const animation of element.getAnimations()) animation.finish();
    });
    await expect(overlay).toHaveCount(0);
    await expect(page.getByRole('heading', { name: 'Docs', exact: true })).toBeFocused();
    expect(fixture.writes).toEqual([]);
    expect(fixture.unexpected).toEqual([]);
    expect(fixture.errors).toEqual([]);
  });
}

test('LOCAL a command focuses the committed owned Agent heading', async ({ page, baseURL }) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  await page.route('**/api/v1/documents?*', (route) =>
    route.fulfill({ json: { items: [], next: null } }),
  );
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/artifacts');
  await expect(page.getByRole('heading', { name: 'Artifacts', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Search', exact: true }).press('Enter');
  const field = page.getByRole('combobox', { name: 'Search commands' });
  await field.fill(fixture.agent.id);
  await expect(page.getByRole('option', { name: /Untitled task/ })).toBeVisible();
  await field.press('Enter');
  await expect(page).toHaveURL(`/agents/${fixture.agent.id}`);
  await expect(page).toHaveTitle('Untitled task · CMA');
  await expect(page.getByRole('heading', { name: 'Untitled task', exact: true })).toBeFocused();
  expect(fixture.writes).toEqual([]);
  expect(fixture.unexpected).toEqual([]);
  expect(fixture.errors).toEqual([]);
});

for (const fails of [false, true]) {
  test(`LOCAL cold Gateway command exposes loading and handles module failure=${String(fails)}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalStartup();
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/telemetry/browser', (route) => route.fulfill({ status: 204 }));
    const gatewayReads: string[] = [];
    await page.route('**/api/event-gateway/**', (route) => {
      const path = new URL(route.request().url()).pathname;
      gatewayReads.push(path);
      return route.fulfill({
        json: path.endsWith('/auth/session')
          ? gatewaySession
          : path.endsWith('/channel-capabilities')
            ? channelCapabilities
            : { items: [], next_cursor: null },
      });
    });
    let failNext = fails;
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    let requested!: () => void;
    const request = new Promise<void>((resolve) => {
      requested = resolve;
    });
    await page.route(
      /\/(?:assets\/EventGatewayPortal-[^/]+\.js|src\/services\/EventGatewayPortal\.tsx)(?:\?.*)?$/,
      async (route) => {
        requested();
        await pending;
        if (failNext) {
          failNext = false;
          await route.abort('failed');
        } else await route.continue();
      },
    );
    await page.goto('/docs');
    const docs = page.getByRole('heading', { name: 'Docs', exact: true });
    await expect(docs).toBeVisible();
    await page.keyboard.press('Control+k');
    const field = page.getByRole('combobox', { name: 'Search commands' });
    await expect(field).toBeFocused();
    await field.fill('Gateway');
    try {
      await field.press('Enter');
      await request;
      await expect(page.getByRole('status', { name: 'Loading Event Gateway' })).toBeVisible();
      expect(gatewayReads).toEqual([]);
      await expect(page.getByRole('dialog', { name: 'Command menu' })).toHaveCount(0);
    } finally {
      release();
    }
    if (fails) {
      await expect(page.getByRole('heading', { name: 'This page couldn’t open' })).toBeVisible();
      await page.getByRole('button', { name: 'Reload page' }).press('Enter');
      await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
    } else {
      await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
    }
    expect(fixture.errors).toEqual([]);
    expect(fixture.unexpected).toEqual([]);
    expect(fixture.writes).toEqual([]);
  });
}
