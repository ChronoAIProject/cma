import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

const fragment = '#how';
const destination = 'How it works';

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
  await page.goto('about:blank');
  await page.goto('/#sign-in-landing-how');
  await expect(heading).toBeInViewport({ ratio: 1 });
});

test('LOCAL signed-out controls keep a keyboard focus outline in forced colors', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'reduce' });
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/auth/session', (route) => route.fulfill({ json: { authenticated: false } }));
  await page.goto('/');
  const start = page.getByRole('button', { name: 'Get Started' });
  await expect(start).toBeVisible();
  const skip = page.getByRole('link', { name: 'Skip to main content' });
  await page.keyboard.press('Tab');
  await expect(page.getByRole('link', { name: 'CMA home' })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(skip).toBeFocused();
  await expect(skip).toHaveCSS('outline-width', '2px');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('main')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(start).toBeFocused();
  await expect(start).toHaveCSS('outline-style', 'solid');
  await expect(start).toHaveCSS('outline-width', '2px');
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL the landing auth check stays quiet at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'no-preference' });
      await page.addInitScript((value) => {
        localStorage.setItem('cma:appearance', value);
        const obsolete = 'canvas, .landing__character, .character-avatar';
        new MutationObserver((changes) => {
          for (const { addedNodes } of changes) {
            for (const node of addedNodes) {
              if (
                node instanceof Element &&
                (node.matches(obsolete) || node.querySelector(obsolete))
              )
                document.documentElement.dataset.legacyCharacter = '';
            }
          }
        }).observe(document, { childList: true, subtree: true });
      }, theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      let releaseSession!: () => void;
      const session = new Promise<void>((resolve) => {
        releaseSession = resolve;
      });
      await page.route('**/auth/session', async (route) => {
        await session;
        await route.fulfill({ json: { authenticated: false } });
      });

      try {
        await page.goto('/');
        const loading = page.getByRole('status', { name: 'Loading', exact: true });
        await expect(loading).toBeInViewport({ ratio: 1 });
        await expect(loading.locator('canvas, .agent-mascot')).toHaveCount(0);
        await expect(loading.locator('.shell-loading__brand img:visible')).toHaveCount(
          width === 390 ? 0 : 1,
        );
        expect(await loading.evaluate((node) => node.getAnimations({ subtree: true }))).toEqual([]);
        await page.screenshot({ path: info.outputPath('auth-check.png') });
      } finally {
        releaseSession();
      }
      await expect(page.getByRole('button', { name: 'Get Started' })).toBeEnabled();
      await expect(page.locator('html')).not.toHaveAttribute('data-legacy-character');
      await page.emulateMedia({ reducedMotion: 'reduce' });
      const hero = page.locator('.sign-in-landing__brand');
      await expect(hero.locator('.agent-mascot__poster')).toBeVisible();
      await expect(hero.locator('.agent-mascot__sprite')).toHaveCount(0);

      await page.route('**/auth/session', (route) =>
        route.fulfill({
          json: { authenticated: true, subject: 'local-owner', capabilities: [] },
        }),
      );
      await page.goto('/agent-manager');
      const welcome = page.getByRole('region', { name: 'Welcome to CMA' });
      await expect(welcome.getByRole('heading')).toBeInViewport({ ratio: 1 });
      const poster = welcome.locator('.agent-mascot__poster');
      await expect(poster).toBeInViewport({ ratio: 1 });
      await expect(poster).toHaveAttribute('src', new RegExp(`poster-${theme}`));
      await expect(welcome.locator('.agent-mascot__sprite')).toHaveCount(0);
      await expect(page.locator('html')).not.toHaveAttribute('data-legacy-character');
      await page.screenshot({ path: info.outputPath('welcome.png') });
      expect(boundary.errors).toEqual([]);
    });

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
        route.fulfill({
          status: 401,
          json: {
            authenticated: false,
            legal_terms: {
              version: '2026-11-30',
              terms_url: 'https://legal.example.test/terms',
              privacy_url: 'https://legal.example.test/privacy',
            },
          },
        }),
      );
      await page.goto('/');
      const body = page.locator('body');
      if (theme === 'dark') await expect(body).toHaveAttribute('data-ds-dark-theme', '');
      else await expect(body).not.toHaveAttribute('data-ds-dark-theme');

      const start = page.getByRole('button', { name: 'Get Started', exact: true });
      const shortcut = page.getByRole('link', { name: 'See how it works', exact: true });
      const heading = page.getByRole('heading', { level: 2, name: destination, exact: true });
      const next = page.getByRole('contentinfo').getByRole('link', { name: 'Terms of Service' });
      const restingShadow = await start.evaluate((button) => getComputedStyle(button).boxShadow);
      expect(restingShadow).toMatch(/ 0px 6px 0px 0px$/);
      await start.focus();
      await expect(start).toHaveCSS('outline-width', '2px');
      await expect(start).toHaveCSS('outline-offset', '3px');
      expect(await start.evaluate((button) => getComputedStyle(button, '::after').boxShadow)).toBe(
        restingShadow,
      );
      await page.keyboard.press('Tab');
      await expect(shortcut).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(page).toHaveURL(`/${fragment}`);
      await expect(heading).toBeFocused();
      await expect(heading).toBeInViewport({ ratio: 1 });
      await expect(heading.and(page.locator(':focus-visible'))).toBeFocused();
      await expect(heading).toHaveCSS('outline-style', 'none');
      expect(
        await heading.evaluate((node) => {
          const topBar = document.querySelector('.sign-in-landing__header');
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
        expect(nodes[0]?.name?.value).toBe(destination.toUpperCase());
        expect(nodes[0]?.properties).toContainEqual({
          name: 'focused',
          value: expect.objectContaining({ value: true }),
        });
      } finally {
        await cdp.detach();
      }

      await page.keyboard.press('Tab');
      await expect(next).toBeFocused();
      await shortcut.press('Enter');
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

test('LOCAL landing sprites keep playing until motion is paused', async ({ page, baseURL }) => {
  await page.setViewportSize({ width: 1600, height: 1400 });
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/auth/session', (route) => route.fulfill({ json: { authenticated: false } }));
  await page.clock.install();
  await page.goto('/');
  const sprites = page.locator('.sign-in-landing .agent-mascot__sprite img:visible');
  const posters = page.locator('.sign-in-landing .agent-mascot__poster');
  await expect(sprites).toHaveCount(4);
  await page.clock.fastForward(5000);
  await expect(sprites).toHaveCount(4);
  const pause = page.getByRole('button', { name: 'Pause mascot animation' });
  await pause.press('Enter');
  const play = page.getByRole('button', { name: 'Play mascot animation' });
  await expect(play).toBeFocused();
  await expect(sprites).toHaveCount(0);
  await expect(posters).toHaveCount(4);
  await play.press('Enter');
  await expect(sprites).toHaveCount(4);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(pause).toBeHidden();
  await expect(sprites).toHaveCount(0);
  await expect(posters).toHaveCount(4);
});

for (const [width, theme] of [
  [375, 'light'],
  [1440, 'dark'],
] as const) {
  test(`LOCAL landing controls match the title-screen states at ${width}px in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' });
    if (theme === 'dark')
      await page.addInitScript(() => localStorage.setItem('cma:appearance', 'dark'));
    await new LocalStartup().route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({ json: { authenticated: false } }),
    );
    await page.goto('/');
    const landing = page.locator('.sign-in-landing');
    await expect(landing).toHaveAttribute('data-landing-theme', theme);
    await expect(landing).toHaveCSS('-webkit-font-smoothing', 'auto');
    const themeButton = landing.getByRole('button', { name: /Switch to .* theme/ });
    expect(await themeButton.locator('svg').boundingBox()).toMatchObject({ width: 18, height: 18 });
    const themeFill = theme === 'light' ? 'rgb(255, 255, 255)' : 'rgb(23, 32, 25)';
    const themeBounds = await themeButton.boundingBox();
    await themeButton.hover();
    await expect(themeButton).toHaveCSS('background-color', themeFill);
    await page.mouse.down();
    try {
      expect(await themeButton.boundingBox()).toEqual(themeBounds);
      await expect(themeButton).toHaveCSS('background-color', themeFill);
    } finally {
      await page.mouse.move(0, 0);
      await page.mouse.up();
    }

    const start = landing.getByRole('button', { name: 'Get Started' });
    await expect(start).toHaveCSS('line-height', 'normal');
    const restingY = (await start.boundingBox())!.y;
    const lime = 'rgb(200, 243, 76)';
    await start.hover();
    await expect(start).toHaveCSS('background-color', lime);
    expect((await start.boundingBox())!.y - restingY).toBe(2);
    await page.mouse.down();
    try {
      await expect(start).toHaveCSS('background-color', lime);
      expect((await start.boundingBox())!.y - restingY).toBe(6);
    } finally {
      await page.mouse.move(0, 0);
      await page.mouse.up();
    }

    const how = landing.getByRole('link', { name: 'See how it works' });
    await how.hover();
    await expect(how).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  });
}
