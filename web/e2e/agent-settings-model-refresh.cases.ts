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
  await composer.getByRole('button', { name: /^Agent settings:/ }).click();
  const chip = composer.getByRole('button', { name: /^Model and reasoning effort/ });
  await expect(chip).toHaveText('GPT-6 High');
  await chip.click();
  const card = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  const model = card.getByRole('button', { name: 'Model', exact: true });
  const effort = card.getByRole('slider', { name: 'Reasoning effort' });
  const menu = page.getByRole('menu', { name: 'Model', exact: true });
  await model.click();
  const selected = menu.getByRole('menuitemradio', { name: 'GPT-6', exact: true });
  await expect(selected).toHaveAttribute('aria-checked', 'true');
  await selected.click();
  await expect(model).toHaveAttribute('aria-expanded', 'false');
  await expect(chip).toHaveText('GPT-6 High');

  try {
    refreshRequested = true;
    await page.evaluate(() => window.dispatchEvent(new Event('focus')));
    await expect.poll(() => reads).toBe(1);
    await expect(card).toHaveCount(0);
  } finally {
    releaseRefresh();
  }
  await composer.getByRole('button', { name: /Agent settings:.*Guarded/ }).click();
  const apply = composer.getByRole('button', { name: 'Apply settings' });
  await expect(composer.getByRole('button', { name: 'Permission mode' })).toHaveText('Guarded');
  await expect(chip).toHaveText('GPT-6 High');
  await expect(apply).toHaveCount(0);
  await chip.click();
  await model.click();
  await menu.getByRole('menuitemradio', { name: 'Fast model', exact: true }).click();
  await expect(chip).toHaveText('Fast model High');
  await effort.press('ArrowLeft');
  await expect(chip).toHaveText('Fast model Medium');
  await expect(apply).toBeEnabled();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});
