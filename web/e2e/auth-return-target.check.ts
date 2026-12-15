import { test, expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { LocalSignIn } from './auth-return-target.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL initial identity outage has one alert at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      let attempts = 0;
      await page.route('**/auth/session', (route) => {
        if (++attempts > 1) return route.fallback();
        return route.fulfill({
          status: 503,
          json: { code: 'identity_unavailable', retryable: true },
        });
      });
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const time = Date.now();
      await page.clock.install({ time: time - 60_000 });
      await page.clock.pauseAt(time);
      await page.goto('/agent-manager');

      const announcements = page.getByRole('alert').filter({ hasText: /\S/ });
      await expect(announcements).toHaveCount(1);
      const alert = announcements.and(page.locator('main'));
      await expect(alert).toMatchAriaSnapshot(`
        - alert:
          - /children: equal
          - heading "The identity service is temporarily unavailable" [level=1]
          - paragraph: Retrying automatically. You can also try again now.
          - button "Retry now"
      `);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.keyboard.press('Tab');
      const retry = alert.getByRole('button', { name: 'Retry now', exact: true });
      await expect(retry).toBeFocused();
      await expect(retry).toBeInViewport();
      await page.screenshot({ path: info.outputPath(`identity-outage-${width}-${theme}.png`) });
      expect(attempts).toBe(1);

      if (theme === 'light') {
        await page.keyboard.press('Enter');
      } else {
        await page.clock.fastForward(2999);
        expect(attempts).toBe(1);
        await page.clock.fastForward(501);
      }
      await expect(announcements).toHaveCount(0);
      await expect(page.getByRole('textbox', { name: 'Your task' })).toBeVisible();
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}

for (const width of [1440, 390]) {
  for (const [opened, restored] of [
    ['/docs#sign-in-landing-how', '/docs'],
    ['/docs/event-gateway', '/docs/event-gateway'],
    ['/usage', '/usage'],
    ['/operations', '/agent-manager'],
  ]) {
    test(`LOCAL explicit sign-in returns from ${opened} at ${width}px`, async ({
      page,
      baseURL,
    }) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      const auth = new LocalSignIn();
      try {
        await boundary.route(page, baseURL!);
        await metrics.route(page);
        await auth.route(page, baseURL!);
        await page.setViewportSize({ width, height: 900 });
        await page.goto(opened!);
        const start = page.getByRole('button', { name: 'Get Started', exact: true });
        await expect(start).toBeVisible();
        expect(auth.targets).toEqual([]);
        await start.click();
        await expect(page).toHaveURL(`${auth.origin}/provider`);
        expect(auth.targets).toEqual([restored]);
        await page.getByRole('link', { name: 'Complete local sign-in' }).click();
        await expect(page).toHaveURL(`${baseURL}${restored}`);
        const destination =
          restored === '/usage'
            ? page.getByRole('dialog', { name: 'Your usage' })
            : page.getByRole('heading', {
                name:
                  restored === '/docs'
                    ? 'Docs'
                    : restored === '/docs/event-gateway'
                      ? 'Event Gateway Protocol'
                      : /^Good (morning|afternoon|evening)\.$/,
                exact: true,
              });
        await expect(destination).toBeVisible();
        await page.reload();
        await expect(destination).toBeVisible();
        await expect(page).toHaveURL(`${baseURL}${restored}`);
        expect(auth.targets).toEqual([restored]);
        expect(auth.callbacks).toBe(1);
        expect(auth.errors).toEqual([]);
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      } finally {
        await auth.close();
      }
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL pixel brand signed-out landing at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((appearance) => {
        if (localStorage.getItem('cma:appearance') === null)
          localStorage.setItem('cma:appearance', appearance);
      }, theme);
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await new LocalUsageMetrics().route(page);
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
      const landing = page.locator('.sign-in-landing');
      await expect(landing.getByRole('button', { name: 'Get Started' })).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
      await landing
        .locator('img')
        .evaluateAll((images) =>
          Promise.all(images.map((image) => (image as HTMLImageElement).decode())),
        );
      await expect(landing.getByRole('heading', { level: 1, name: 'Cloud Agents' })).toBeVisible();
      await expect(landing.getByRole('img', { name: 'CMA' })).toBeVisible();
      await expect(landing.locator('.agent-mascot__poster')).toHaveCount(4);
      await expect(landing.locator('.agent-mascot__sprite')).toHaveCount(0);
      for (const region of [landing.getByRole('main'), landing.getByRole('contentinfo')]) {
        await expect(region.getByRole('link', { name: 'Terms of Service' })).toHaveAttribute(
          'href',
          'https://legal.example.test/terms',
        );
        await expect(region.getByRole('link', { name: 'Privacy Notice' })).toHaveAttribute(
          'href',
          'https://legal.example.test/privacy',
        );
      }
      await expect(page.getByRole('complementary', { name: 'Application navigation' })).toHaveCount(
        0,
      );
      expect(await landing.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(
        true,
      );
      expect(await landing.getByRole('banner').boundingBox()).toMatchObject({ height: 73 });
      expect(await landing.locator('.sign-in-landing__brand img').boundingBox()).toMatchObject({
        width: width === 390 ? expect.closeTo(128, 1) : 192,
      });
      const naturalSizes = await landing
        .locator('.agent-mascot__poster')
        .evaluateAll((images: HTMLImageElement[]) =>
          images.map(({ naturalWidth, naturalHeight }) => [naturalWidth, naturalHeight]),
        );
      expect(naturalSizes).toEqual(Array.from({ length: 4 }, () => [64, 64]));
      for (const sprite of await landing.locator('.sign-in-landing__step-art img').all()) {
        expect(await sprite.boundingBox()).toMatchObject({ width: 128, height: 128 });
      }
      const stages = landing.locator('.sign-in-landing__step-art');
      for (const stage of await stages.all()) {
        const box = (await stage.boundingBox())!;
        expect(await stage.locator('img').boundingBox()).toMatchObject({
          y: expect.closeTo(box.y + 56, 1),
        });
      }
      await expect(landing.locator('.sign-in-landing__pips span:not([data-filled])')).toHaveCount(
        3,
      );
      await expect(
        landing.locator('.sign-in-landing__pips span:not([data-filled])').first(),
      ).toHaveCSS('border-top-color', theme === 'light' ? 'rgb(185, 200, 180)' : 'rgb(76, 95, 82)');
      if (width === 390) {
        const lines = await landing
          .getByText('Guide your Agent', { exact: false })
          .evaluate((p) => {
            const text = p.firstChild!;
            const range = document.createRange();
            const words = Array.from((text.textContent ?? '').matchAll(/\S+/g));
            const rows = new Map<number, string[]>();
            for (const { 0: word, index } of words) {
              range.setStart(text, index);
              range.setEnd(text, index + word.length);
              const top = range.getBoundingClientRect().top;
              const line = rows.get(top) ?? [];
              line.push(word);
              rows.set(top, line);
            }
            return Array.from(rows.values(), (line) => line.join(' '));
          });
        expect(lines.at(-1)).toBe('together.');
      }
      const lockup = landing.getByRole('img', { name: 'CMA' });
      expect(await lockup.boundingBox()).toMatchObject({
        x: width === 390 ? 16 : 184,
        y: expect.closeTo(width === 390 ? 22.75 : 20, 0),
        width: expect.closeTo(width === 390 ? 109.2 : 132, 1),
        height: expect.closeTo(width === 390 ? 26.5 : 32, 1),
      });
      expect(
        await lockup.evaluate((image: HTMLImageElement) => ({
          width: image.naturalWidth,
          height: image.naturalHeight,
          rendering: getComputedStyle(image).imageRendering,
        })),
      ).toEqual({ width: 276, height: 67, rendering: 'auto' });
      // Verify the actual themed foregrounds on the surface behind each text.
      const contrast = await landing.evaluate((root) => {
        const channels = (color: string) => color.match(/[\d.]+/g)!.map(Number);
        const luma = (color: string) =>
          channels(color)
            .slice(0, 3)
            .map((v) => {
              const c = v / 255;
              return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
            })
            .reduce((sum, c, i) => sum + c * ([0.2126, 0.7152, 0.0722][i] ?? 0), 0);
        return [...root.querySelectorAll('h1,h2,h3,p,button,a')].map((element) => {
          let background = getComputedStyle(element).backgroundColor;
          for (
            let parent = element.parentElement;
            channels(background)[3] === 0 && parent;
            parent = parent.parentElement
          )
            background = getComputedStyle(parent).backgroundColor;
          const fg = luma(getComputedStyle(element).color);
          const hero = element.closest('.sign-in-landing__hero');
          const bareStage = hero && getComputedStyle(hero).backgroundColor === background;
          // The lightest checker tile is the lowest-contrast part of the green stage.
          const bg = bareStage
            ? luma(
                channels(background)
                  .map((channel) => channel * 0.93 + 255 * 0.07)
                  .join(','),
              )
            : luma(background);
          return {
            text: element.textContent,
            ratio: (Math.max(fg, bg) + 0.05) / (Math.min(fg, bg) + 0.05),
          };
        });
      });
      expect(contrast.filter(({ ratio }) => ratio < 4.5)).toEqual([]);
      const evidence = process.env.CMA_BRAND_EVIDENCE;
      if (evidence) {
        const height = await landing.evaluate((element) => element.scrollHeight + 1);
        const original = page.viewportSize()!;
        await page.setViewportSize({ width, height });
        await page.evaluate(
          () =>
            new Promise<void>((resolve) =>
              requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
            ),
        );
        await page.screenshot({ path: `${evidence}/${width}-${theme}.png` });
        await page.setViewportSize(original);
      }
      await page.screenshot({ path: info.outputPath(`${width}-${theme}.png`) });
      const main = landing.getByRole('main');
      const footer = landing.getByRole('contentinfo');
      const toggle = landing.getByRole('button', {
        name: `Switch to ${theme === 'light' ? 'dark' : 'light'} theme`,
      });
      const controls = [
        landing.getByRole('link', { name: 'CMA home' }),
        landing.getByRole('link', { name: 'Skip to main content' }),
        ...(width > 640 ? [landing.getByRole('link', { name: 'How it works', exact: true })] : []),
        toggle,
        main.getByRole('button', { name: 'Get Started' }),
        main.getByRole('link', { name: 'See how it works' }),
        main.getByRole('link', { name: 'Terms of Service' }),
        main.getByRole('link', { name: 'Privacy Notice' }),
        footer.getByRole('link', { name: 'Terms of Service' }),
        footer.getByRole('link', { name: 'Privacy Notice' }),
      ];
      for (const control of controls) {
        await page.keyboard.press('Tab');
        await expect(control).toBeFocused();
        await expect(control).toHaveCSS('outline-style', 'solid');
      }
      const nextTheme = theme === 'light' ? 'dark' : 'light';
      await toggle.press('Enter');
      await expect(landing).toHaveCSS('color-scheme', nextTheme);
      expect(await page.evaluate(() => localStorage.getItem('cma:appearance'))).toBe(theme);
      await page.reload();
      await expect(landing).toHaveCSS('color-scheme', theme);
      // Browser zoom halves the space available for layout in CSS pixels.
      await page.setViewportSize({ width: width / 2, height: 480 });
      expect(await landing.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(
        true,
      );
      await expect(landing.getByRole('link', { name: 'See how it works' })).toHaveAttribute(
        'href',
        '#how',
      );
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
