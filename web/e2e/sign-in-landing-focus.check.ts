import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const fragment = '#sign-in-landing-how';
const destination = 'From a first thought to work in motion';

test('LOCAL opens a direct signed-out section link on a narrow screen after the session check', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 320, height: 720 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await new LocalStartup().route(page, baseURL!);
  let releaseSession!: () => void;
  const session = new Promise<void>((resolve) => {
    releaseSession = resolve;
  });
  await page.route('**/auth/session', async (route) => {
    await session;
    await route.fulfill({ json: { authenticated: false } });
  });

  const heading = page.getByRole('heading', { name: destination, exact: true });
  try {
    await page.goto(`/${fragment}`);
    await expect(heading).toHaveCount(0);
  } finally {
    releaseSession();
  }
  await expect(heading).toBeInViewport({ ratio: 1 });
  await expect(page).toHaveURL(`/${fragment}`);
  await page.reload();
  await expect(heading).toBeInViewport({ ratio: 1 });
});

test('LOCAL signed-out service buttons keep a keyboard focus outline in forced colors', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'reduce' });
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/auth/session', (route) => route.fulfill({ json: { authenticated: false } }));
  await page.goto('/');
  await page.getByRole('link', { name: 'See how it works' }).press('Enter');

  for (const name of ['Open Agent Manager', 'Open Event Gateway']) {
    await page.keyboard.press('Tab');
    const button = page.getByRole('button', { name, exact: true });
    await expect(button).toBeFocused();
    await expect(button).toHaveCSS('outline-style', 'solid');
    await expect(button).toHaveCSS('outline-width', '2px');
  }
  await expect(page.getByRole('button', { name: 'Open Agent Manager' })).toHaveCSS(
    'outline-style',
    'none',
  );
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL the landing shortcut focuses its heading at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => {
        if (location.protocol === 'http:') localStorage.setItem('cma:appearance', value);
      }, theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route('**/auth/session', (route) =>
        route.fulfill({ json: { authenticated: false } }),
      );
      await page.goto('/');
      const body = page.locator('body');
      if (theme === 'dark') await expect(body).toHaveAttribute('data-ds-dark-theme', '');
      else await expect(body).not.toHaveAttribute('data-ds-dark-theme');

      const start = page.getByRole('button', { name: 'Get Started', exact: true });
      const shortcut = page.getByRole('link', { name: 'See how it works', exact: true });
      const heading = page.getByRole('heading', { level: 2, name: destination, exact: true });
      const next = page.getByRole('button', { name: 'Open Agent Manager', exact: true });
      await start.focus();
      await page.keyboard.press('Tab');
      await expect(shortcut).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL(`/${fragment}`);
      await expect(heading).toBeFocused();
      await expect(heading).toBeInViewport({ ratio: 1 });
      await expect(heading.and(page.locator(':focus-visible'))).toBeFocused();
      await expect(heading).not.toHaveCSS('box-shadow', 'none');
      expect(
        await heading.evaluate((node) => {
          const topBar = document.querySelector('.frame__topbar');
          return node.getBoundingClientRect().top - (topBar?.getBoundingClientRect().bottom ?? 0);
        }),
      ).toBeGreaterThan(0);

      const cdp = await page.context().newCDPSession(page);
      try {
        const { root } = await cdp.send('DOM.getDocument');
        const { nodeId } = await cdp.send('DOM.querySelector', {
          nodeId: root.nodeId,
          selector: fragment,
        });
        const { nodes } = await cdp.send('Accessibility.getPartialAXTree', {
          nodeId,
          fetchRelatives: false,
        });
        expect(nodes[0]?.role?.value).toBe('heading');
        expect(nodes[0]?.name?.value).toBe(destination);
        expect(nodes[0]?.properties).toContainEqual({
          name: 'focused',
          value: expect.objectContaining({ value: true }),
        });
      } finally {
        await cdp.detach();
      }

      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(shortcut).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(heading).toBeFocused();

      await page.goto('about:blank');
      await page.goto(`/${fragment}`);
      await expect(heading).toBeInViewport({ ratio: 1 });
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
