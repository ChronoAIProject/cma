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

const updatedTerms = {
  version: '2026-12-01',
  terms_url: 'https://legal.example.test/terms-current',
  privacy_url: 'https://legal.example.test/privacy-current',
};

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL terms version conflicts require fresh confirmation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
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
      let checks = 0;
      const acceptances: unknown[] = [];
      let release!: () => void;
      const reload = new Promise<void>((resolve) => {
        release = resolve;
      });
      await page.route('**/api/v1/account/legal-consent', async (route) => {
        if (route.request().method() === 'PUT') {
          const input: unknown = route.request().postDataJSON();
          acceptances.push(input);
          if (acceptances.length === 1)
            return route.fulfill({
              status: 409,
              json: {
                code: 'legal_terms_version_mismatch',
                detail: 'Review the current terms version before accepting it.',
              },
            });
          expect(input).toEqual({ version: updatedTerms.version });
          return route.fulfill({ json: { ...updatedTerms, accepted_at: localTime } });
        }
        expect(route.request().method()).toBe('GET');
        checks += 1;
        if (checks === 1) return route.fulfill({ json: { ...terms, accepted_at: null } });
        await reload;
        return route.fulfill({ json: { ...updatedTerms, accepted_at: null } });
      });

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const review = page.getByRole('dialog', { name: 'Review the terms' });
      const accept = review.getByRole('button', { name: 'Accept and continue' });
      const load = review.getByRole('button', { name: 'Load current terms' });
      const oldAcceptance = { version: terms.version };
      await page.goto('/usage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await expect(review).toContainText(`version ${terms.version}`);
      await accept.click();
      await expect(review.getByRole('alert')).toContainText('These terms have been updated.');
      await expect(review.getByRole('alert')).toBeFocused();
      await expect(accept).toHaveCount(0);
      await expect(review.getByRole('button', { name: 'Sign out' })).toBeEnabled();
      await expect(usage).toHaveCount(0);
      expect(acceptances).toEqual([oldAcceptance]);
      await page.screenshot({ path: info.outputPath('version-conflict.png') });

      try {
        await load.press('Enter');
        await expect(review.getByRole('button', { name: 'Loading current terms…' })).toBeDisabled();
        await expect(accept).toHaveCount(0);
        expect(acceptances).toEqual([oldAcceptance]);
      } finally {
        release();
      }
      await expect(review).toContainText(`version ${updatedTerms.version}`);
      const termsLink = review.getByRole('link', { name: 'Terms of Service' });
      await expect(termsLink).toHaveAttribute('href', updatedTerms.terms_url);
      await expect(termsLink).toBeFocused();
      await expect
        .poll(() =>
          termsLink.evaluate((link) => {
            const bounds = link.getBoundingClientRect();
            const body = link.closest('.modal__body')!.getBoundingClientRect();
            return {
              focusVisible: link.matches(':focus-visible'),
              hasRing: getComputedStyle(link).boxShadow !== 'none',
              ringFits:
                Math.min(
                  bounds.top - body.top,
                  bounds.left - body.left,
                  body.right - bounds.right,
                  body.bottom - bounds.bottom,
                ) >= 4,
            };
          }),
        )
        .toEqual({ focusVisible: true, hasRing: true, ringFits: true });
      await expect(review.getByRole('link', { name: 'Privacy Notice' })).toHaveAttribute(
        'href',
        updatedTerms.privacy_url,
      );
      await expect(review.getByRole('alert')).toHaveCount(0);
      await expect(usage).toHaveCount(0);
      expect(checks).toBe(2);
      expect(acceptances).toEqual([oldAcceptance]);
      await page.screenshot({ path: info.outputPath('current-terms.png') });

      await accept.click();
      await expect(usage).toBeVisible();
      await expect(review).toHaveCount(0);
      await expect(page).toHaveURL(`${baseURL}/usage`);
      expect(acceptances).toEqual([oldAcceptance, { version: updatedTerms.version }]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
