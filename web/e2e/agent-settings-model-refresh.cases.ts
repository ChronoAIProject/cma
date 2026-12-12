import { test, expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';

test('LOCAL choosing the checked model preserves reasoning effort through a settings refresh', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/agents/agt_contract/models', (route) =>
    route.fulfill({
      json: {
        models: [
          { id: 'gpt-6', label: 'GPT-6', available: true },
          { id: 'fast', label: 'Fast model', available: true },
          { id: 'restricted', label: 'Restricted model', available: false },
        ],
      },
    }),
  );
  const settings = {
    model: 'gpt-6',
    reasoning_effort: 'high',
    permission_mode: 'autonomous',
  };
  let reads = 0;
  let refreshRequested = false;
  let releaseRefresh!: () => void;
  const refresh = new Promise<void>((resolve) => {
    releaseRefresh = resolve;
  });
  await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', async (route) => {
    if (route.request().method() !== 'GET') return route.fallback();
    if (refreshRequested) {
      reads += 1;
      await refresh;
      return route.fulfill({ json: { ...settings, permission_mode: 'guarded' } });
    }
    return route.fulfill({ json: settings });
  });
  await page.goto('/agents/agt_contract');
  const composer = page.getByRole('form', { name: 'Message Agent' });

  const chip = composer.getByRole('button', { name: /^Model and reasoning effort:/ });
  await expect(chip).toHaveText('gpt-6 High');
  await chip.click();
  const card = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  const model = card.getByRole('radiogroup', { name: 'Model', exact: true });
  const effort = card.getByRole('slider', { name: 'Reasoning effort' });
  const selected = model.getByRole('radio', { name: 'GPT-6', exact: true });
  await expect(selected).toBeChecked();
  const unavailable = model.getByRole('radio', { name: 'Restricted model', exact: true });
  await expect(unavailable).toBeDisabled();
  await expect(unavailable).toHaveAccessibleDescription('This Agent cannot select this model yet.');
  await selected.click();
  await expect(model).toBeVisible();
  await expect(chip).toHaveText('GPT-6 High');

  try {
    refreshRequested = true;
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await expect.poll(() => reads).toBe(1);
    await expect(card).toHaveCount(0);
  } finally {
    releaseRefresh();
  }
  const apply = composer.getByRole('button', { name: 'Apply settings' });
  await expect(composer.getByRole('button', { name: 'Permission mode' })).toHaveText('Guarded');
  await expect(chip).toHaveAccessibleName(/Model and reasoning effort: gpt-6, High/i);
  await expect(apply).toHaveCount(0);
  await chip.click();
  await model.getByRole('radio', { name: 'Fast model', exact: true }).check();
  await expect(chip).toHaveText('Fast model High');
  await effort.press('ArrowLeft');
  await expect(chip).toHaveText('Fast model Medium');
  await expect(apply).toBeEnabled();
  await card.getByRole('button', { name: 'Reset to current settings' }).click();
  await expect(selected).toBeChecked();
  await expect(effort).toHaveAttribute('aria-valuetext', 'High');
  await expect(apply).toHaveCount(0);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

test('LOCAL the model chip alone starts the catalog read and closing the dialog aborts it', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const catalogPath = '**/api/v1/agents/agt_contract/models';
  let reads = 0;
  await page.route(catalogPath, (route) => {
    if (++reads === 1) return;
    return route.fulfill({
      json: { models: [{ id: 'fast', label: 'Fast model', available: true }] },
    });
  });
  await page.goto('/agents/agt_contract');
  const composer = page.getByRole('form', { name: 'Message Agent' });
  const chip = composer.getByRole('button', { name: /^Model and reasoning effort:/ });
  const permission = composer.getByRole('button', { name: 'Permission mode', exact: true });
  await expect(chip).toBeVisible();
  await expect(composer.getByRole('button', { name: /^Agent settings/ })).toHaveCount(0);
  await expect(
    composer.getByRole('region', { name: 'Agent settings', includeHidden: true }),
  ).toHaveCount(0);
  await permission.click();
  await expect(page.getByRole('menu', { name: 'Permission mode' })).toBeVisible();
  await page.keyboard.press('Escape');
  expect(reads).toBe(0);

  const [read] = await Promise.all([page.waitForRequest(catalogPath), chip.click()]);
  const dialog = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  await expect(dialog.getByText('Loading available models…')).toBeVisible();
  const [failed] = await Promise.all([
    page.waitForEvent('requestfailed', { predicate: (request) => request === read }),
    page.keyboard.press('Escape'),
  ]);
  expect(failed.failure()?.errorText).toContain('ABORTED');
  await expect(dialog).toHaveCount(0);
  await expect(chip).toBeFocused();
  await chip.click();
  await expect(dialog.getByRole('radio', { name: 'Fast model' })).toBeEnabled();
  expect(reads).toBe(2);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

for (const width of [390, 1440]) {
  test(`LOCAL composer keeps its bounds with a long draft and open controls at ${width}px`, async ({
    page,
    baseURL,
  }) => {
    const boundary = new LocalStartup();
    await boundary.route(page, baseURL!);
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/agents/agt_contract');
    const form = page.getByRole('form', { name: 'Message Agent' });
    const box = form.locator('.agent-composer__box');
    const field = form.getByRole('textbox', { name: 'Message', exact: true });
    const model = form.getByRole('button', { name: /^Model and reasoning effort:/ });
    const permission = form.getByRole('button', { name: 'Permission mode', exact: true });
    await expect(model).toBeVisible();
    await expect(permission).toBeVisible();
    await expect(field).toHaveValue('');
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    const bounds = await box.boundingBox();
    expect(bounds).toBeTruthy();
    const draft = Array.from({ length: 60 }, (_, i) => `Draft line ${i + 1}`).join('\n');
    await field.fill(draft);
    expect(await field.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    await expect(box).toBeInViewport({ ratio: 1 });
    expect(await box.boundingBox()).toEqual(bounds);
    for (const [button, overlay] of [
      [model, page.getByRole('dialog', { name: 'Model and reasoning effort' })],
      [permission, page.getByRole('menu', { name: 'Permission mode' })],
    ] as const) {
      await button.click();
      await expect(overlay).toBeVisible();
      expect(await box.boundingBox()).toEqual(bounds);
      await page.keyboard.press('Escape');
      await expect(overlay).toBeHidden();
      expect(await box.boundingBox()).toEqual(bounds);
    }
    for (const name of ['Context usage', 'Turn token usage']) {
      await form.getByRole('button', { name, exact: true }).hover();
      await expect(page.getByRole('tooltip')).toBeVisible();
      expect(await box.boundingBox()).toEqual(bounds);
      await page.mouse.move(0, 0);
      await expect(page.getByRole('tooltip')).toBeHidden();
      expect(await box.boundingBox()).toEqual(bounds);
    }
    await expect(field).toHaveValue(draft);
    await field.fill('');
    expect(await box.boundingBox()).toEqual(bounds);
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  });
}
