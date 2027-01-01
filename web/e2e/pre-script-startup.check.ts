import { expect, test, type Page } from '@playwright/test';

const anonymous = { status: 401, json: { authenticated: false } };

async function applicationChunk(page: Page): Promise<string> {
  const document = await page.request.get('/');
  expect(document.ok()).toBe(true);
  const path = (await document.text()).match(
    /<meta name="cma-application-module" content="([^"]+)">/,
  )?.[1];
  if (!path) throw new Error('The compiled document does not identify its application module');
  return new URL(path, document.url()).href;
}

function gate() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

async function observeFrames(page: Page, width: number, theme: 'light' | 'dark') {
  await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript((scheme) => {
    localStorage.setItem('cma:appearance', scheme);
    const frames = { loading: 0, reactLoading: 0, blank: 0, movement: 0 };
    Reflect.set(window, 'startupFrames', frames);
    let startingBounds: number[] | undefined;
    const sample = () => {
      if (document.querySelector('.sign-in-landing h1')) return;
      const shell = Array.from(document.querySelectorAll('.shell-loading--branded')).find((node) =>
        node.checkVisibility({ visibilityProperty: true }),
      );
      if (shell) {
        frames.loading += 1;
        if (shell.id !== 'cma-startup') frames.reactLoading += 1;
        const bounds = Array.from(
          shell.querySelectorAll('.shell-loading__brand, .shell-loading__page > .skeleton'),
          (node) => {
            const { x, y, width, height } = node.getBoundingClientRect();
            return [x, y, width, height];
          },
        ).flat();
        const initial = (startingBounds ??= bounds);
        frames.movement = Math.max(
          frames.movement,
          ...bounds.map((value, index) => Math.abs(value - (initial[index] ?? 0))),
        );
      } else if (frames.loading > 0) {
        frames.blank += 1;
      }
      requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  }, theme);
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL held application import keeps startup visible at ${width}px in ${theme}`, async ({
      page,
    }, info) => {
      await observeFrames(page, width, theme);
      const application = gate();
      const account = gate();
      let accountRequested = false;
      await page.route('**/auth/session', async (route) => {
        accountRequested = true;
        await account.pending;
        await route.fulfill(anonymous);
      });
      await page.route(await applicationChunk(page), async (route) => {
        await application.pending;
        await route.continue();
      });
      await page.goto('/', { waitUntil: 'domcontentloaded' });
      await expect.poll(() => accountRequested).toBe(true);
      await expect(page.locator('#cma-startup')).toBeVisible();
      await new Promise((resolve) => setTimeout(resolve, 1200));
      await expect(page.locator('#cma-startup')).toBeVisible();
      await page.screenshot({ path: info.outputPath('held-import.png') });
      application.release();
      await expect(page.getByRole('status', { name: 'Loading', exact: true })).toBeVisible();
      await expect(page.locator('#cma-startup')).toHaveCount(0);
      await expect
        .poll(() => page.evaluate(() => Reflect.get(window, 'startupFrames').reactLoading))
        .toBeGreaterThan(0);
      account.release();
      await expect(page.getByRole('button', { name: 'Get Started' })).toBeVisible();
      const frames = await page.evaluate(() => Reflect.get(window, 'startupFrames'));
      expect(frames.loading).toBeGreaterThan(0);
      expect(frames).toMatchObject({ blank: 0, movement: 0 });
    });

    test(`LOCAL rejected application import can be reloaded at ${width}px in ${theme}`, async ({
      page,
    }, info) => {
      await observeFrames(page, width, theme);
      const reject = gate();
      await page.route('**/auth/session', (route) => route.fulfill(anonymous));
      await page.route(
        await applicationChunk(page),
        async (route) => {
          await reject.pending;
          await route.abort('failed');
        },
        { times: 1 },
      );
      await page.goto('/', { waitUntil: 'domcontentloaded' });
      await expect(page.locator('#cma-startup')).toBeVisible();
      reject.release();
      const recovery = page.getByRole('alert').filter({ hasText: 'This page couldn’t open' });
      await expect(recovery).toBeVisible();
      const reload = page.getByRole('link', { name: 'Reload page', exact: true });
      await expect(reload).toBeVisible();
      await page.keyboard.press('Tab');
      await expect(reload).toBeFocused();
      await page.screenshot({ path: info.outputPath('failed-import.png') });
      await reload.press('Enter');
      await expect(page.getByRole('button', { name: 'Get Started' })).toBeVisible();
    });

    for (const run of [1, 2, 3]) {
      test(`LOCAL fast sign-in has no startup flash at ${width}px in ${theme} (${run})`, async ({
        page,
      }) => {
        await observeFrames(page, width, theme);
        await page.route('**/auth/session', (route) => route.fulfill(anonymous));
        await page.goto('/', { waitUntil: 'domcontentloaded' });
        await expect(page.getByRole('button', { name: 'Get Started' })).toBeVisible();
        const frames = await page.evaluate(() => Reflect.get(window, 'startupFrames'));
        expect(frames.loading).toBe(0);
      });
    }
  }
}
