import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';
import { expectShadow } from './helpers/shadow';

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
        if (checks === 2)
          return route.fulfill({
            status: 503,
            json: { status: 503, title: 'Temporarily unavailable', code: 'store_failed' },
          });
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

      const signOut = review.getByRole('button', { name: 'Sign out' });
      await page.keyboard.press('Shift+Tab');
      await expect(load).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(signOut).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(load).toBeFocused();
      await page.keyboard.press('Enter');
      const failed = review.getByRole('alert');
      await expect(failed).toHaveText('We could not load the current terms. Try again.');
      await expect(failed).toBeFocused();
      await page.screenshot({ path: info.outputPath('reload-failed.png') });
      await page.keyboard.press('Shift+Tab');
      await expect(load).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(signOut).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await expect(load).toBeFocused();

      try {
        await page.keyboard.press('Enter');
        await expect(review.getByRole('button', { name: 'Loading current terms…' })).toBeDisabled();
        await expect(review.getByRole('status')).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(signOut).toBeFocused();
        await page.keyboard.press('Shift+Tab');
        await expect(signOut).toBeFocused();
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
        .toEqual({ focusVisible: true, ringFits: true });
      await expectShadow(termsLink);
      await expect(review.getByRole('link', { name: 'Privacy Notice' })).toHaveAttribute(
        'href',
        updatedTerms.privacy_url,
      );
      await expect(review.getByRole('alert')).toHaveCount(0);
      await expect(usage).toHaveCount(0);
      expect(checks).toBe(3);
      expect(acceptances).toEqual([oldAcceptance]);
      await page.screenshot({ path: info.outputPath('current-terms.png') });

      const privacyLink = review.getByRole('link', { name: 'Privacy Notice' });
      for (const next of [privacyLink, signOut, accept, termsLink]) {
        await page.keyboard.press('Tab');
        await expect(next).toBeFocused();
      }
      await page.keyboard.press('Shift+Tab');
      await expect(accept).toBeFocused();
      await page.keyboard.press('Enter');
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

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL failed consent acceptance keeps keyboard focus inside the active dialog at ${width}px in ${theme}`, async ({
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
      const acceptances: unknown[] = [];
      let release!: () => void;
      let pending = new Promise<void>((resolve) => {
        release = resolve;
      });
      await page.route('**/api/v1/account/legal-consent', async (route) => {
        if (route.request().method() === 'GET')
          return route.fulfill({ json: { ...terms, accepted_at: null } });
        expect(route.request().method()).toBe('PUT');
        acceptances.push(route.request().postDataJSON());
        await pending;
        if (acceptances.length === 1)
          return route.fulfill({
            status: 403,
            json: {
              status: 403,
              title: 'Sign-in required',
              code: 'legal_consent_sign_in_required',
            },
          });
        if (acceptances.length === 2) return route.abort('failed');
        return route.fulfill({ json: { ...terms, accepted_at: localTime } });
      });

      const usage = page.getByRole('dialog', { name: 'Your usage' });
      const review = page.getByRole('dialog', { name: 'Review the terms' });
      const accept = review.getByRole('button', { name: 'Accept and continue' });
      const termsLink = review.getByRole('link', { name: 'Terms of Service' });
      const privacyLink = review.getByRole('link', { name: 'Privacy Notice' });
      const signOut = review.getByRole('button', { name: 'Sign out' });
      await page.goto('/usage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await expect(termsLink).toBeFocused();
      for (const next of [privacyLink, signOut, accept]) {
        await page.keyboard.press('Tab');
        await expect(next).toBeFocused();
      }
      for (const [index, expected] of [
        'Your sign-in could not be confirmed.',
        'Your acceptance could not be recorded.',
      ].entries()) {
        await page.keyboard.press('Enter');
        try {
          await expect(review.getByRole('button', { name: 'Accepting…' })).toBeDisabled();
          await expect(termsLink).toBeFocused();
          for (const key of ['Tab', 'Shift+Tab', 'Shift+Tab', 'Tab']) {
            await page.keyboard.press(key);
            await expect
              .poll(() => review.evaluate((dialog) => dialog.contains(document.activeElement)))
              .toBe(true);
          }
          expect(acceptances).toHaveLength(index + 1);
          await expect(usage).toHaveCount(0);
        } finally {
          release();
        }
        const alert = review.getByRole('alert');
        await expect(alert).toContainText(expected);
        await expect(alert).toBeFocused();
        await expect(page.getByRole('dialog')).toHaveCount(1);
        await expect(usage).toHaveCount(0);
        await expect(accept).toBeEnabled();
        await page.screenshot({ path: info.outputPath(`acceptance-failed-${index}.png`) });
        // The message follows the document links in the dialog's focus order.
        for (const next of [
          privacyLink,
          termsLink,
          accept,
          signOut,
          privacyLink,
          termsLink,
          accept,
        ]) {
          await page.keyboard.press('Shift+Tab');
          await expect(next).toBeFocused();
        }
        for (const next of [termsLink, privacyLink, signOut, accept]) {
          await page.keyboard.press('Tab');
          await expect(next).toBeFocused();
        }
        pending = new Promise<void>((resolve) => {
          release = resolve;
        });
      }
      try {
        await page.keyboard.press('Enter');
        await expect(review.getByRole('button', { name: 'Accepting…' })).toBeDisabled();
        await expect(usage).toHaveCount(0);
      } finally {
        release();
      }
      await expect(usage).toBeVisible();
      await expect(review).toHaveCount(0);
      await expect
        .poll(() => usage.evaluate((dialog) => dialog.contains(document.activeElement)))
        .toBe(true);
      expect(acceptances).toEqual(Array.from({ length: 3 }, () => ({ version: terms.version })));
      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }
}
