import { test, expect } from '@playwright/test';
import type { TriggerPreview } from '../src/api-client/index';
import { limitFocusLayout, limitFocusLayouts } from './limit-focus-layout.fixture';
import { LocalStartup, recorded } from './agent-startup-fixtures';
import {
  insideViewport,
  lifecycleViewports,
  navigation,
  noEffects,
  taskAdmission,
} from './resource-lifecycle.fixture';

for (const state of ['closed', 'unavailable'] as const) {
  test(`LOCAL ${state} registration removes signup without starting work`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({ json: { authenticated: false } }),
    );
    let available = true;
    await page.route('**/auth/signup-options', (route) =>
      !available && state === 'unavailable'
        ? route.fulfill({ status: 503, json: { code: 'unavailable' } })
        : route.fulfill({
            json: {
              social_providers: ['github'],
              email_signup: true,
              invite_code_required: false,
              register_available: available,
            },
          }),
    );
    await page.route('**/api/v1/triggers/public/public_contract', (route) =>
      route.fulfill({
        json: {
          ...recorded<TriggerPreview>('triggers.json', 'triggers-preview'),
          always_review: true,
        },
      }),
    );
    await page.goto('/t/public_contract');
    const register = page.getByRole('button', { name: 'Create account', exact: true });
    await expect(register).toBeVisible();
    noEffects(boundary);
    available = false;
    await page.reload();
    await expect(
      page.getByText(
        state === 'closed'
          ? 'New accounts are not available. Sign in to an existing account.'
          : 'Account options are unavailable. You can still sign in to an existing account.',
        { exact: true },
      ),
    ).toBeVisible();
    await expect(register).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Try it', exact: true })).toBeEnabled();
    await expect(page).toHaveURL(/\/t\/public_contract$/);
    noEffects(boundary);
  });
}

for (const viewport of lifecycleViewports) {
  test(`LOCAL task page and contextual modal controls remain reachable at ${viewport.width}x${viewport.height}`, async ({
    page,
    baseURL,
  }, info) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await taskAdmission(page);
    await page.setViewportSize(viewport);
    await page.goto(`/sandboxes/${boundary.sandbox.id}`);
    await navigation(page, true);
    await page
      .getByRole('complementary', { name: 'Application navigation' })
      .getByRole('button', { name: 'New agent', exact: true })
      .click();
    await navigation(page, false);
    await expect(page).toHaveURL(`${baseURL}/agent-manager`);
    await expect(
      page.getByRole('heading', { name: /^Good (morning|afternoon|evening)\.$/ }),
    ).toBeVisible();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    const task = page.getByRole('textbox', { name: 'Your task', exact: true });
    await task.click();
    await task.pressSequentially('Keep this task');
    await task.press('Shift+Enter');
    await task.pressSequentially('and this line');
    await expect(task).toHaveValue('Keep this task\nand this line');
    await page.keyboard.press('Tab');
    await expect(page.getByRole('button', { name: 'Cloud computer', exact: true })).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(page.getByRole('button', { name: 'Add git repo', exact: true })).toBeFocused();
    await page.keyboard.press('Tab');
    const start = page.getByRole('button', { name: 'Start task', exact: true });
    await expect(start).toBeFocused();
    await start.click({ trial: true });
    await insideViewport(start);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
      true,
    );

    // This action has a real parent and a modal; global New agent is a page.
    await page.goto(`/sandboxes/${boundary.sandbox.id}`);
    await page.getByRole('tab', { name: 'Machine', exact: true }).click();
    const workspaces = page.getByRole('region', { name: 'Workspaces', exact: true });
    const open = workspaces.getByRole('button', { name: 'Add workspace', exact: true });
    await open.click();
    const dialog = page.getByRole('dialog', { name: 'New workspace', exact: true });
    await expect(dialog.locator('.modal__body')).toBeVisible();
    await dialog.getByRole('button', { name: 'Workspace source', exact: true }).click();
    await page
      .getByRole('listbox', { name: 'Workspace source' })
      .getByRole('option', { name: 'Clone a GitHub repository', exact: true })
      .click();
    const repository = dialog.getByLabel('GitHub repository URL');
    await repository.fill('https://github.com/example/repository');
    await repository.click();
    await expect(repository).toHaveValue('https://github.com/example/repository');
    await dialog.getByLabel('Workspace name').fill('lifecycle-fixture');
    await dialog.getByLabel('Branch or ref (optional)').fill('main');
    const create = dialog.getByRole('button', { name: 'Create workspace', exact: true });
    await create.click({ trial: true });
    await insideViewport(dialog);
    await insideViewport(create);
    await page.screenshot({
      path: info.outputPath(`modal-${viewport.width}x${viewport.height}-footer.png`),
    });
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toHaveCount(0);
    await expect(open).toBeFocused();
    await open.press('Enter');
    await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(dialog).toHaveCount(0);
    await expect(open).toBeFocused();
    noEffects(boundary);
  });
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Workspace name validation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await page.goto(`/sandboxes/${boundary.sandbox.id}`);
      await page.getByRole('tab', { name: 'Machine', exact: true }).click();
      const workspaces = page.getByRole('region', { name: 'Workspaces', exact: true });
      await workspaces.getByRole('button', { name: 'Add workspace', exact: true }).click();
      const dialog = page.getByRole('dialog', { name: 'New workspace', exact: true });
      const name = dialog.getByRole('textbox', { name: 'Workspace name' });
      const source = dialog.getByRole('button', { name: 'Workspace source' });
      const create = dialog.getByRole('button', { name: 'Create workspace' });
      await expect(source).toHaveText('Empty workspace');
      await expect(name).toHaveAccessibleDescription(/1–64 characters/);
      for (const invalid of ['示例 space & #', 'a'.repeat(101)]) {
        await name.fill(invalid);
        await name.press('Tab');
        await expect(name).toHaveValue(invalid);
        await expect(name).toHaveAttribute('aria-invalid', 'true');
        await expect(dialog.getByRole('alert')).toHaveText(/Start with an ASCII letter or digit/);
        await expect(create).toBeDisabled();
        expect(boundary.writes).toEqual([]);
      }
      await insideViewport(dialog);
      await insideViewport(create);
      await page.screenshot({ path: info.outputPath(`workspace-name-${width}-${theme}.png`) });

      await name.fill('contract-project');
      await expect(name).not.toHaveAttribute('aria-invalid', 'true');
      await expect(dialog.getByRole('alert')).toHaveCount(0);
      await expect(source).toHaveText('Empty workspace');
      const admission = page.waitForResponse(
        (response) =>
          response.request().method() === 'POST' &&
          new URL(response.url()).pathname ===
            `/api/v1/sandboxes/${boundary.sandbox.id}/workspaces/inline`,
      );
      await create.click();
      expect((await admission).status()).toBe(201);
      await expect(dialog).toHaveCount(0);
      expect(boundary.writes).toEqual([
        {
          path: `/api/v1/sandboxes/${boundary.sandbox.id}/workspaces/inline`,
          key: expect.any(String),
          body: { source: { type: 'empty' }, name: 'contract-project' },
        },
      ]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const layout of limitFocusLayouts) {
  test(`LOCAL public account options honor Retry-After and keep focus at ${layout.width}px in ${layout.theme}`, async ({
    page,
    baseURL,
  }) => {
    await limitFocusLayout(page, layout);
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({ json: { authenticated: false } }),
    );
    let reads = 0;
    let finishRecheck!: () => void;
    const recheckResponse = new Promise<void>((resolve) => {
      finishRecheck = resolve;
    });
    await page.route('**/auth/signup-options', async (route) => {
      if (++reads === 1)
        return route.fulfill({
          status: 429,
          headers: { 'Retry-After': '3' },
          json: { code: 'rate_limited', detail: 'Request budget exhausted.' },
        });
      await recheckResponse;
      return route.fulfill({
        json: {
          social_providers: [],
          email_signup: true,
          invite_code_required: false,
          register_available: true,
        },
      });
    });
    await page.route('**/api/v1/triggers/public/public_contract', (route) =>
      route.fulfill({
        json: {
          ...recorded<TriggerPreview>('triggers.json', 'triggers-preview'),
          always_review: true,
        },
      }),
    );
    await page.goto('/t/public_contract');
    await expect(page.locator('html')).toHaveCSS('color-scheme', layout.theme);
    const register = page.getByRole('button', { name: 'Create account', exact: true });
    const recheck = page.getByRole('button', { name: 'Check account options' });
    const start = page.getByRole('button', { name: 'Try it', exact: true });
    await expect(page.getByRole('main').getByRole('alert')).toContainText(
      /Too many requests.*Try again after.*UTC/,
    );
    await expect(register).toHaveCount(0);
    await expect(recheck).toBeDisabled();
    await expect(start).toBeDisabled();
    expect(reads).toBe(1);
    await expect(recheck).toBeEnabled();
    await recheck.press('Enter');
    try {
      await expect(recheck).toBeFocused();
      await expect(recheck).toHaveAttribute('aria-disabled', 'true');
      await expect(
        page.getByRole('status').filter({ hasText: 'Checking account options' }),
      ).toBeVisible();
      await page.keyboard.press('Enter');
      await expect.poll(() => reads).toBe(2);
    } finally {
      finishRecheck();
    }
    await expect(register).toBeFocused();
    await expect(register).toBeEnabled();
    await expect(start).toBeEnabled();
    expect(reads).toBe(2);
    noEffects(boundary);
  });

  test(`LOCAL owner Sandbox allowance refusal keeps focus at ${layout.width}px in ${layout.theme}`, async ({
    page,
    baseURL,
  }) => {
    await limitFocusLayout(page, layout);
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await taskAdmission(page);
    let submissions = 0;
    await page.route('**/api/agent-manager/v1/agents', (route) => {
      expect(route.request().method()).toBe('POST');
      submissions += 1;
      return route.fulfill({
        status: 429,
        json: { code: 'sandbox_limit_reached', detail: 'Owner limit.', limit: 7, live: 7 },
      });
    });
    await page.goto('/agent-manager');
    await expect(page.locator('html')).toHaveCSS('color-scheme', layout.theme);
    const task = page.getByRole('textbox', { name: 'Your task', exact: true });
    const start = page.getByRole('button', { name: 'Start task', exact: true });
    const draft = 'Keep this Sandbox task draft.';
    await task.fill(draft);
    await expect(start).toBeEnabled();
    await start.press('Enter');
    const refusal = page.getByRole('alert').filter({ hasText: 'Sandbox environment limit' });
    await expect(refusal).toContainText('(7/7)');
    await expect(refusal).toBeFocused();
    await expect(task).toHaveValue(draft);
    await expect(task).toBeEditable();
    expect(submissions).toBe(1);
    noEffects(boundary);
  });
}
