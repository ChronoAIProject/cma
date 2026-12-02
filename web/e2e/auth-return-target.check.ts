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

      const alert = page.getByRole('alert');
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
      await expect(alert).toBeHidden();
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
