import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const terms = {
  version: '2026-11-30',
  terms_url: 'https://legal.example.test/terms',
  privacy_url: 'https://legal.example.test/privacy',
};

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Usage waits for terms recovery at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript(
        (appearance) => localStorage.setItem('cma:appearance', appearance),
        theme,
      );
      const boundary = new LocalStartup();
      const metrics = new LocalUsageMetrics();
      await boundary.route(page, baseURL!);
      await metrics.route(page);
      await page.route('**/auth/session', (route) =>
        route.fulfill({
          json: {
            authenticated: true,
            subject: 'local-owner',
            display_name: 'Local owner',
            capabilities: ['use_own_sandboxes'],
            legal_terms: terms,
          },
        }),
      );
      let acceptedAt: string | null = localTime;
      let unavailable = true;
      let checks = 0;
      const acceptances: unknown[] = [];
      let releaseCheck!: () => void;
      const firstCheck = new Promise<void>((resolve) => {
        releaseCheck = resolve;
      });
      let releaseAcceptance!: () => void;
      const acceptance = new Promise<void>((resolve) => {
        releaseAcceptance = resolve;
      });
      await page.route('**/api/v1/account/legal-consent', async (route) => {
        if (route.request().method() === 'PUT') {
          acceptances.push(route.request().postDataJSON());
          await acceptance;
          acceptedAt = localTime;
        } else {
          expect(route.request().method()).toBe('GET');
          checks += 1;
          if (checks === 1) await firstCheck;
          if (unavailable) return route.abort('failed');
        }
        return route.fulfill({ json: { ...terms, accepted_at: acceptedAt } });
      });

      await page.goto('/usage');
      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const review = page.getByRole('dialog', { name: 'Review the terms' });
      const retry = review.getByRole('button', { name: 'Try again' });
      try {
        await expect.poll(() => checks).toBe(1);
      } finally {
        releaseCheck();
      }
      await expect(review.getByRole('alert')).toHaveText(
        'We could not check whether you have accepted these terms.',
      );
      // Let the independently loaded Usage bundle settle before checking which dialog owns focus.
      await page.waitForLoadState('networkidle');
      await expect(page.getByRole('dialog')).toHaveCount(1);
      await expect(usage).toHaveCount(0);
      await review.getByRole('button', { name: 'Sign out' }).click({ trial: true });
      await expect
        .poll(() => review.evaluate((dialog) => dialog.contains(document.activeElement)))
        .toBe(true);
      await retry.click({ trial: true });
      await page.screenshot({ path: info.outputPath(`terms-unavailable-${width}-${theme}.png`) });

      unavailable = false;
      await retry.click();
      await expect(usage).toBeVisible();
      await expect(review).toHaveCount(0);
      await expect
        .poll(() => usage.evaluate((dialog) => dialog.contains(document.activeElement)))
        .toBe(true);
      expect(checks).toBe(2);
      expect(acceptances).toEqual([]);
      await expect(page).toHaveURL(`${baseURL}/usage`);

      acceptedAt = null;
      await page.reload();
      const accept = review.getByRole('button', { name: 'Accept and continue' });
      await expect(accept).toBeVisible();
      await expect(page.getByRole('dialog')).toHaveCount(1);
      try {
        await accept.click();
        await expect(review.getByRole('button', { name: 'Accepting…' })).toBeDisabled();
        await expect(usage).toHaveCount(0);
      } finally {
        releaseAcceptance();
      }
      await expect(usage).toBeVisible();
      await expect(review).toHaveCount(0);
      expect(acceptances).toEqual([{ version: terms.version }]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
