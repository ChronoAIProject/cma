import { expect } from '@playwright/test';
import type { TriggerPreview } from '@cma/client';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import { expectFieldError } from './field-error';
import { publisherFixture } from './public-journeys.fixture';
import { test } from './screenshot-regression.fixture';

test('Trigger Publisher title validation', async ({ page, baseURL, capture }) => {
  await publisherFixture(page, baseURL!, 'secondOwner');
  await page.goto('/triggers/manage');
  await page.getByLabel('Model', { exact: true }).fill('fixture-model');
  const next = page.getByRole('button', { name: 'Next', exact: true });
  await next.press('Enter');
  await next.press('Enter');
  await next.press('Enter');
  const title = page.getByRole('textbox', { name: 'title', exact: true });
  await expect(title).toBeFocused();
  await expectFieldError(title, 'Enter a title of 1 to 120 bytes.');
  await capture('trigger-publisher-title-validation');
});

test('Public Trigger preview retry', async ({ page, baseURL, capture }) => {
  await new LocalStartup().route(page, baseURL!);
  await page.route('**/auth/session', (route) =>
    route.fulfill({ status: 401, json: { authenticated: false } }),
  );
  const preview = {
    ...recorded<TriggerPreview>('triggers.json', 'triggers-preview'),
    always_review: true,
  };
  let reads = 0;
  await page.route('**/api/v1/triggers/public/public_example', (route) =>
    ++reads === 1
      ? route.fulfill({
          status: 503,
          json: { code: 'trigger_service_unavailable', detail: 'Synthetic preview failure.' },
        })
      : route.fulfill({ json: preview }),
  );
  await page.goto('/t/public_example');
  await expect(page.getByRole('heading', { name: 'Page unavailable' })).toBeVisible();
  await page.getByRole('banner').getByRole('link', { name: 'CMA', exact: true }).focus();
  await page.keyboard.press('Tab');
  const retry = page.getByRole('button', { name: 'Try again', exact: true });
  await expect(retry).toBeFocused();
  if (page.viewportSize()?.width === 390) {
    await expect(retry).toHaveCSS('height', '44px');
  }
  await capture('public-trigger-preview-error');
  await retry.press('Enter');
  await expect(page.getByRole('heading', { name: preview.title, exact: true })).toBeVisible();
});
