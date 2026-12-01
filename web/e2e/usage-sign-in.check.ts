import { expect, test } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Usage recovers from an expired sign-in at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      let signedIn = true;
      let allowUsage = true;
      let rejectedReports = 0;
      const requestedSandboxes: (string | undefined)[] = [];
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.emulateMedia({ colorScheme: theme });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await metrics.session(page);
      await page.route('**/auth/session', (route) =>
        signedIn
          ? route.fallback()
          : route.fulfill({ status: 401, json: { authenticated: false } }),
      );
      await page.route('**/api/v1/usage/metrics/reports**', (route) => {
        if (route.request().method() === 'POST') {
          requestedSandboxes.push(route.request().postDataJSON().filters?.sandbox_id);
        }
        if (signedIn && allowUsage) return route.fallback();
        rejectedReports += 1;
        return route.fulfill({
          status: signedIn ? 403 : 401,
          json: {
            code: signedIn ? 'forbidden' : 'not_authenticated',
            title: signedIn ? 'Access refused' : 'Authentication required',
          },
        });
      });
      await page.route('**/auth/login?*', (route) => {
        expect(new URL(route.request().url()).searchParams.get('return_to')).toBe('/usage');
        return route.fulfill({
          contentType: 'text/html',
          body:
            '<a href="/auth/callback?cancelled">Cancel fixture sign-in</a>' +
            '<a href="/auth/callback?signed-in">Complete fixture sign-in</a>',
        });
      });
      await page.route('**/auth/callback?*', (route) => {
        signedIn = new URL(route.request().url()).searchParams.has('signed-in');
        return route.fulfill({ status: 303, headers: { location: '/usage' } });
      });

      const dialog = page.getByRole('dialog', { name: 'Your usage' });
      const row = dialog.getByRole('button', { name: 'Research Sandbox', exact: true });
      await page.goto('/usage?sandbox=sbx-1');
      await expect(row).toBeVisible();
      signedIn = false;
      await dialog.getByRole('button', { name: 'Refresh usage', exact: true }).click();
      await expect(dialog.getByRole('alert')).toContainText('Your sign-in has expired');
      await expect(page.locator('body')).toHaveJSProperty('scrollWidth', width);
      await expect(row).toHaveCount(0);
      await expect(dialog.getByRole('button', { name: 'Retry usage' })).toHaveCount(0);
      await expect(dialog.getByRole('button', { name: 'Refresh usage' })).toHaveCount(0);
      await page.screenshot({ path: info.outputPath('usage-sign-in-expired.png') });

      const beforeSignIn = rejectedReports;
      await dialog.getByRole('link', { name: 'Sign in again' }).click();
      await page.getByRole('link', { name: 'Cancel fixture sign-in' }).click();
      await expect(dialog).toHaveCount(0);
      const signIn = page.getByRole('button', { name: 'Get Started', exact: true });
      await expect(signIn).toBeVisible();
      expect(rejectedReports).toBe(beforeSignIn);

      allowUsage = false;
      const beforeAuthorizedReturn = requestedSandboxes.length;
      await signIn.click();
      await page.getByRole('link', { name: 'Complete fixture sign-in' }).click();
      await expect(dialog.getByRole('alert')).toContainText('Usage access unavailable');
      await expect(dialog.getByRole('link', { name: 'Sign in again' })).toHaveCount(0);
      await expect(row).toHaveCount(0);
      expect(requestedSandboxes.slice(beforeAuthorizedReturn)).toEqual(['sbx-1']);

      allowUsage = true;
      await dialog.getByRole('button', { name: 'Retry usage' }).click();
      await expect(row).toBeVisible();
      await expect(dialog.getByRole('alert')).toHaveCount(0);
    });
  }
}
