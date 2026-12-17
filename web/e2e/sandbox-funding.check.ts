import { expect, test, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { LocalUsageMetrics } from './usage-metrics.fixture';

const retained = ['read_history', 'download_files', 'delete_sandbox', 'top_up'];
const spending = ['create_sandbox', 'resume_sandbox', 'new_conversation', 'continue_compute'];
const checkoutOrigin = 'https://identity.example';
const checkoutConfigured =
  process.env.VITE_CMA_NYXID_CHECKOUT_ORIGIN?.replace(/\/$/, '') === checkoutOrigin;

async function standingFixture(page: Page, origin: string) {
  const backend = new LocalStartup();
  await backend.route(page, origin);
  await new LocalUsageMetrics().route(page);
  const reads: (string | null)[] = [];
  let state: 'restricted' | 'grace' | 'normal' | 'outage' | 'disabled' = 'restricted';
  let revision = 42;
  await page.route('**/api/v1/account/sandbox-standing*', async (route) => {
    const query = new URL(route.request().url()).searchParams;
    expect(route.request().method()).toBe('GET');
    expect(route.request().postData()).toBeNull();
    expect([...query.keys()].every((key) => key === 'min_standing_revision')).toBe(true);
    reads.push(query.get('min_standing_revision'));
    if (state === 'disabled') return route.fulfill({ json: { enabled: false } });
    if (state === 'outage') {
      return route.fulfill({
        status: 503,
        headers: { 'Retry-After': '5' },
        json: {
          error: {
            type: 'server_error',
            code: 'sandbox_funding_unavailable',
            message: 'Unavailable.',
            param: null,
            reason_code: 'funding_unavailable',
            retryable: true,
            account_ref: null,
            standing_revision: null,
            top_up_url: null,
          },
        },
      });
    }
    const now = Date.now();
    const checkout = new URL('/billing/top-up', checkoutOrigin);
    checkout.searchParams.set('return_to', origin + '/usage?billing_return=1');
    return route.fulfill({
      json: {
        enabled: true,
        standing: {
          schema_version: 1,
          owner_ref: { issuer: 'https://identity.example', subject: 'local-owner', kind: 'user' },
          account_ref: 'fixture-account',
          service_id: 'cma-sandbox',
          standing_revision: String(revision),
          policy_version: 'fixture-policy',
          funding_state: state,
          reason_code:
            state === 'restricted'
              ? 'buffer_exceeded'
              : state === 'grace'
                ? 'within_negative_buffer'
                : 'ok',
          observed_at_ms: String(now),
          valid_until_ms: String(now + 120_000),
          allowed_actions: state === 'restricted' ? retained : [...spending, ...retained],
          usage_watermark: 'fixture-cursor',
          top_up_url: checkout.href,
        },
      },
    });
  });
  return {
    backend,
    reads,
    set(next: typeof state) {
      state = next;
      if (next === 'normal' || next === 'grace') revision++;
    },
  };
}

for (const width of [390, 1440]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test.describe('LOCAL funding ' + width + 'px ' + colorScheme, () => {
      test.use({ viewport: { width, height: 900 }, colorScheme });
      test('returns to the current account decision and checks again by keyboard', async ({
        page,
        baseURL,
      }) => {
        const fixture = await standingFixture(page, baseURL!);
        await page.goto('/usage?billing_return=1');
        const usage = page.getByRole('dialog', { name: 'Your usage' });
        const restricted = usage.getByText('Your account is restricted.', { exact: true });
        await expect(restricted).toBeVisible();
        await expect(page).toHaveURL(/\/usage$/);
        await expect(usage.getByText(/Your account is still restricted/)).toBeVisible();
        await expect(
          usage.getByText(/^Compute charges stop after pause\. Retained disk continues/),
        ).toBeVisible();
        await expect(usage.getByText(/exported Deliverables can be downloaded now/)).toBeVisible();
        const checkout = usage.getByRole('link', { name: 'Top up in NyxID' });
        await expect(checkout).toHaveCount(checkoutConfigured ? 1 : 0);
        if (checkoutConfigured) {
          await expect(checkout).toHaveAttribute('href', /^https:\/\/identity\.example\//);
          const box = await checkout.boundingBox();
          expect(box && box.x + box.width).toBeLessThanOrEqual(width);
        }
        await expect(
          usage.getByRole('status').filter({ hasText: 'Your account is restricted.' }),
        ).toHaveAttribute('aria-live', 'polite');

        const recheck = usage.getByRole('button', { name: 'Recheck billing status' });
        await recheck.focus();
        fixture.set('outage');
        await recheck.press('Enter');
        await expect(usage.getByText('Billing status is temporarily unavailable')).toBeVisible();
        await expect(restricted).toHaveCount(0);
        const retry = usage.getByRole('button', { name: 'Retry billing check' });
        await expect(retry).toBeFocused();
        await expect(checkout).toHaveCount(0);
        fixture.set('normal');
        await retry.press('Enter');
        await expect(usage.getByText('Usage and billing are managed by NyxID')).toBeVisible();
        await expect(checkout).toHaveCount(0);
        expect(fixture.reads).toContain('42');
        expect(fixture.backend.writes).toEqual([]);
      });
    });
  }
}

test('LOCAL grace is quiet outside the notice and disabled enforcement has no funding UI', async ({
  page,
  baseURL,
}) => {
  const fixture = await standingFixture(page, baseURL!);
  fixture.set('grace');
  await page.goto('/usage');
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage.getByText(/Your Sandbox is still available/)).toBeVisible();
  await expect(usage.getByRole('link', { name: 'Top up in NyxID' })).toHaveCount(
    checkoutConfigured ? 1 : 0,
  );
  fixture.set('disabled');
  await page.reload();
  await expect.poll(() => fixture.reads.length).toBeGreaterThan(1);
  await expect(usage.getByRole('link', { name: 'Top up in NyxID' })).toHaveCount(0);
  await expect(
    usage.getByText(/billing status|managed by NyxID|balance is slightly negative/),
  ).toHaveCount(0);
  expect(fixture.backend.writes).toEqual([]);
});

test('LOCAL a fresh eligible decision enables only manual Resume', async ({ page, baseURL }) => {
  const fixture = await standingFixture(page, baseURL!);
  const { backend } = fixture;
  backend.sandbox = {
    ...backend.sandbox,
    status: 'paused',
    lifecycle: { pause: { allowed: false, reason: 'not_active' }, revive: { allowed: true } },
  };
  await page.goto('/sandboxes/' + backend.sandbox.id);
  const resume = page.getByRole('button', { name: 'Resume', exact: true });
  await expect(page.getByText('Your Sandbox is paused.')).toBeVisible();
  await expect(resume).toBeDisabled();
  const recheck = page.getByRole('button', { name: 'Recheck billing status' });
  fixture.set('normal');
  await recheck.click();
  await expect(resume).toBeEnabled();
  expect(backend.writes).toEqual([]);
});

test('LOCAL separate tabs converge on an eligible update through their own reads', async ({
  page,
  context,
  baseURL,
}) => {
  const other = await context.newPage();
  const first = await standingFixture(page, baseURL!);
  const second = await standingFixture(other, baseURL!);
  const denied = 'Your account is restricted.';
  const enabled = 'Usage and billing are managed by NyxID';
  const usage = page.getByRole('dialog', { name: 'Your usage' });
  const otherUsage = other.getByRole('dialog', { name: 'Your usage' });
  await page.goto('/usage');
  await other.goto('/usage');
  await expect(usage.getByText(denied, { exact: true })).toBeVisible();
  await expect(otherUsage.getByText(denied, { exact: true })).toBeVisible();
  first.set('normal');
  second.set('normal');
  await usage.getByRole('button', { name: 'Recheck billing status' }).click();
  await expect(usage.getByText(enabled)).toBeVisible();
  await expect(otherUsage.getByText(enabled)).toBeVisible({ timeout: 10_000 });
  expect(first.reads).toContain('42');
  expect(second.reads).toContain('42');
  expect(first.backend.writes).toEqual([]);
  expect(second.backend.writes).toEqual([]);
});

test('LOCAL an eligible NyxID return opens the personal Sandbox list without resuming', async ({
  page,
  baseURL,
}) => {
  if (baseURL === undefined) throw new Error('Funding checks need a loopback base URL');
  const fixture = await standingFixture(page, baseURL);
  fixture.set('normal');
  await page.goto('/usage?billing_return=1');

  const usage = page.getByRole('dialog', { name: 'Your usage' });
  await expect(usage.getByText(/Billing status updated/)).toBeVisible();
  await expect(usage.getByRole('button', { name: 'Resume', exact: true })).toHaveCount(0);
  expect(fixture.reads.length).toBeGreaterThanOrEqual(2);
  expect(fixture.backend.writes).toEqual([]);

  await usage.getByRole('button', { name: 'Open your Sandboxes' }).click();
  await expect(page).toHaveURL(/\/agent-manager$/);
  await expect(page.locator('[data-navigation-mode="sandbox"]')).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(page.getByText(fixture.backend.sandbox.name, { exact: true }).first()).toBeVisible();
  expect(fixture.backend.writes).toEqual([]);
});

for (const state of ['disabled', 'outage'] as const) {
  test(
    'LOCAL ordinary navigation stays in task view when funding is ' + state,
    async ({ page, baseURL }) => {
      if (baseURL === undefined) throw new Error('Funding checks need a loopback base URL');
      const fixture = await standingFixture(page, baseURL);
      fixture.set(state);
      await page.goto('/agent-manager?view=sandboxes');
      await expect.poll(() => fixture.reads.length).toBeGreaterThan(0);
      await expect(page.locator('[data-navigation-mode="agent"]')).toHaveAttribute(
        'aria-pressed',
        'true',
      );
      expect(fixture.backend.writes).toEqual([]);
    },
  );
}
