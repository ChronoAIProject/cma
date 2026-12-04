import { expect, test, type BrowserContext, type Locator, type Page } from '@playwright/test';
import type { LegalConsent, TriggerPreview } from '@cma/client';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const previous = {
  version: 'fixture-v1',
  terms_url: 'https://legal.example.test/v1/terms',
  privacy_url: 'https://legal.example.test/v1/privacy',
};
const current = {
  version: 'fixture-v2',
  terms_url: 'https://legal.example.test/v2/terms',
  privacy_url: 'https://legal.example.test/v2/privacy',
};
const acceptedAt = '2026-11-30T01:00:00Z';
const endpoint = '**/api/v1/account/legal-consent';

async function readDocument(page: Page, control: Locator, url: string, title: string) {
  await expect(control).toBeFocused();
  const [document] = await Promise.all([page.waitForEvent('popup'), page.keyboard.press('Enter')]);
  await expect(document).toHaveURL(url);
  await expect(document.getByRole('heading', { name: title })).toBeVisible();
  await document.close();
}

async function verifyConsentEntries(
  page: Page,
  context: BrowserContext,
  baseURL: string,
  width: number,
  theme: 'light' | 'dark',
) {
  await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.addInitScript(
    (appearance) => localStorage.setItem('cma:appearance', appearance),
    theme,
  );
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  await new LocalUsageMetrics().route(page);
  for (const terms of [previous, current]) {
    for (const [url, title] of [
      [terms.terms_url, 'Terms of Service'],
      [terms.privacy_url, 'Privacy Notice'],
    ] as const) {
      await context.route(url, (route) =>
        route.fulfill({
          contentType: 'text/html',
          body: `<!doctype html><title>${title}</title><h1>${title}</h1><p>${terms.version}</p>`,
        }),
      );
    }
  }
  let authenticated = false;
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      status: authenticated ? 200 : 401,
      json: authenticated
        ? {
            authenticated: true,
            subject: 'local-owner',
            display_name: 'Local owner',
            capabilities: ['use_own_sandboxes'],
            legal_terms: previous,
          }
        : { authenticated: false, legal_terms: previous },
    }),
  );
  await page.route('**/auth/signup-options', (route) =>
    route.fulfill({
      json: {
        social_providers: [],
        email_signup: true,
        invite_code_required: false,
        register_available: true,
      },
    }),
  );
  await page.route('**/api/v1/triggers/public/public_contract', (route) =>
    route.fulfill({ json: recorded<TriggerPreview>('triggers.json', 'triggers-preview') }),
  );
  await page.route('**/api/v1/triggers/public/public_contract/entry-intent', (route) => {
    expect(route.request().method()).toBe('POST');
    return route.fulfill({
      json: recorded('triggers.json', 'triggers-entry-intent-without-click-evidence'),
    });
  });
  await page.route('**/api/v1/account/deletion', (route) => {
    expect(route.request().method()).toBe('GET');
    return route.fulfill({
      status: 404,
      json: recorded('account-deletion.json', 'account-deletion-status-before-request'),
    });
  });
  const versionConflict = recorded('legal-consent.json', 'legal-consent-version-mismatch');
  let published = previous;
  let acceptance: LegalConsent | undefined;
  let receiptVisible = true;
  const submitted: unknown[] = [];
  await page.route(endpoint, (route) => {
    const request = route.request();
    if (request.method() === 'GET')
      return route.fulfill({
        json: (receiptVisible && acceptance) || { ...published, accepted_at: null },
      });
    expect(request.method()).toBe('PUT');
    const input: unknown = request.postDataJSON();
    submitted.push(input);
    if (submitted.length === 1)
      return route.fulfill({
        status: 503,
        contentType: 'application/problem+json',
        json: { status: 503, title: 'Temporarily unavailable', code: 'store_failed' },
      });
    if (published === previous) {
      published = current;
      return route.fulfill({
        status: 409,
        contentType: 'application/problem+json',
        json: versionConflict,
      });
    }
    expect(input).toEqual({ version: current.version });
    acceptance = { ...current, accepted_at: acceptedAt };
    return route.fulfill({ json: acceptance });
  });

  const readEntry = async (start: Locator, content: Locator) => {
    const terms = content.getByRole('link', { name: 'Terms of Service', exact: true });
    const privacy = content.getByRole('link', { name: 'Privacy Notice', exact: true });
    await expect(terms).toHaveAttribute('href', previous.terms_url);
    await expect(privacy).toHaveAttribute('href', previous.privacy_url);
    await start.focus();
    await page.keyboard.press('Tab');
    await readDocument(page, terms, previous.terms_url, 'Terms of Service');
    await page.keyboard.press('Tab');
    await readDocument(page, privacy, previous.privacy_url, 'Privacy Notice');
  };
  await test.step('Read both documents from home and registration with the keyboard', async () => {
    await page.goto('/');
    await expect(page.getByRole('button', { name: 'Get Started' })).toBeVisible();
    await readEntry(page.getByRole('link', { name: 'See how it works' }), page.getByRole('main'));
    await page.goto('/t/public_contract');
    const register = page.getByRole('button', { name: 'Create account', exact: true });
    await expect(register).toBeVisible();
    await readEntry(register, page.locator('body'));
    expect(submitted).toEqual([]);
  });

  const review = page.getByRole('dialog', { name: 'Review the terms' });
  const terms = review.getByRole('link', { name: 'Terms of Service', exact: true });
  const privacy = review.getByRole('link', { name: 'Privacy Notice', exact: true });
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  const accept = review.getByRole('button', { name: 'Accept and continue' });
  await test.step('Recover a failed acceptance and explicitly confirm the current version', async () => {
    authenticated = true;
    await page.goto('/usage');
    await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
    await expect(terms).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(privacy).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(terms).toBeFocused();
    await accept.press('Enter');
    await expect(review.getByRole('alert')).toHaveText(
      'Your acceptance could not be recorded. Try again.',
    );
    await expect(review.getByRole('alert')).toBeFocused();
    expect(acceptance).toBeUndefined();

    await page.keyboard.press('Shift+Tab');
    await expect(privacy).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(review.getByRole('button', { name: 'Sign out' })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(accept).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(review.getByRole('alert')).toContainText('These terms have been updated.');
    await expect(accept).toHaveCount(0);
    expect(acceptance).toBeUndefined();
    await review.getByRole('button', { name: 'Load current terms' }).press('Enter');
    await expect(review).toContainText(`version ${current.version}`);
    await readDocument(page, terms, current.terms_url, 'Terms of Service');
    await page.keyboard.press('Tab');
    await readDocument(page, privacy, current.privacy_url, 'Privacy Notice');
    await expect(accept).toBeEnabled();
    expect(submitted).toEqual([{ version: previous.version }, { version: previous.version }]);
    await accept.press('Enter');
    await expect(usage).toBeVisible();
    await expect(review).toHaveCount(0);
    expect(acceptance).toEqual({ ...current, accepted_at: acceptedAt });
  });

  await test.step('Reload the account and reconcile the saved consent with an older session view', async () => {
    const [receipt] = await Promise.all([
      page.waitForResponse(
        (response) =>
          response.url().endsWith('/api/v1/account/legal-consent') &&
          response.request().method() === 'GET',
      ),
      page.reload(),
    ]);
    expect(await receipt.json()).toEqual({ ...current, accepted_at: acceptedAt });
    await expect(usage).toBeVisible();
    await expect(review).toHaveCount(0);
    expect(submitted).toEqual([
      { version: previous.version },
      { version: previous.version },
      { version: current.version },
    ]);
    receiptVisible = false;
    await page.reload();
    await expect(review).toContainText(`version ${current.version}`);
    await expect(usage).toHaveCount(0);
    receiptVisible = true;
  });

  await test.step('Read current documents from the account menu and deletion page with the keyboard', async () => {
    await page.reload();
    await expect(usage).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(usage).toHaveCount(0);
    if (width === 390) await page.getByRole('button', { name: 'Show navigation' }).press('Enter');
    const account = page.getByRole('button', { name: 'Account menu for Local owner' });
    const menu = page.getByRole('menu', { name: 'Account' });
    await account.press('Enter');
    for (const name of ['Docs', 'Usage', 'Terms of Service']) {
      await expect(menu.getByRole('menuitem', { name, exact: true })).toBeFocused();
      if (name !== 'Terms of Service') await page.keyboard.press('ArrowDown');
    }
    await readDocument(
      page,
      menu.getByRole('menuitem', { name: 'Terms of Service' }),
      current.terms_url,
      'Terms of Service',
    );
    await account.press('Enter');
    await expect(menu.getByRole('menuitem', { name: 'Docs' })).toBeFocused();
    for (const name of ['Usage', 'Terms of Service', 'Privacy Notice']) {
      await page.keyboard.press('ArrowDown');
      await expect(menu.getByRole('menuitem', { name, exact: true })).toBeFocused();
    }
    await readDocument(
      page,
      menu.getByRole('menuitem', { name: 'Privacy Notice' }),
      current.privacy_url,
      'Privacy Notice',
    );
    await account.press('Enter');
    await menu.getByRole('menuitem', { name: 'Account deletion' }).press('Enter');
    await expect(
      page.getByRole('heading', { name: 'Account deletion', exact: true }),
    ).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('button', { name: 'Back to CMA' })).toBeFocused();
    await page.keyboard.press('Tab');
    await readDocument(
      page,
      page.getByRole('link', { name: 'Privacy Notice', exact: true }),
      current.privacy_url,
      'Privacy Notice',
    );
    await page.keyboard.press('Shift+Tab');
    await expect(page.getByRole('button', { name: 'Back to CMA' })).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('main')).toBeFocused();
  });
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL terms across home, registration and account survive a version conflict and reload at ${width}px in ${theme}`, async ({
      page,
      context,
      baseURL,
    }) => {
      await verifyConsentEntries(page, context, baseURL!, width, theme);
    });
  }
}
