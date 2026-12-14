import { test, expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const availability of ['missing', 'disabled', 'available'] as const) {
  test(`LOCAL sending during a model refresh after interruption (${availability})`, async ({
    page,
    baseURL,
  }) => {
    const agent = new LocalAgentV2();
    const fast = { id: 'fast', label: 'Fast model', available: true };
    const settings = { model: 'gpt-6', reasoning_effort: 'high', permission_mode: 'autonomous' };
    const writes: unknown[] = [];
    let release!: () => void;
    const refresh = new Promise<void>((resolve) => {
      release = resolve;
    });
    try {
      agent.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      await agent.route(page, baseURL!);
      await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
        if (route.request().method() === 'PATCH') {
          writes.push(route.request().postDataJSON());
          settings.model = fast.id;
        }
        return route.fulfill({ json: { ...settings, pending: false } });
      });
      let reads = 0;
      await page.route('**/api/v1/agents/agt_contract/models', async (route) => {
        if (++reads === 1) return route.fulfill({ json: { models: [fast] } });
        await refresh;
        const models =
          availability === 'missing' ? [] : [{ ...fast, available: availability === 'available' }];
        return route.fulfill({ json: { models } });
      });
      await page.goto('/agents/agt_contract');
      await expect.poll(() => agent.streams.size).toBe(1);
      await expect(page.getByRole('button', { name: 'Stop response' })).toBeEnabled();
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const chip = page.getByRole('button', { name: /^Model and reasoning effort:/ });
      await field.fill('Use the selected model.');
      await chip.click();
      await page.getByRole('radio', { name: fast.label }).check();
      await page.keyboard.press('Escape');
      await expect(chip).toHaveText('gpt-6 High');
      agent.append({ type: 'turn_cancelled', turn_sequence: 1 });
      await expect.poll(() => reads).toBe(2);
      await expect(chip).toHaveText('Fast model High');
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await send.click();
      await expect(send).toBeDisabled();
      expect(agent.writes).toEqual([]);
      release();
      if (availability !== 'available') {
        const warning = page.getByRole('alert').filter({ hasText: 'Your message was not sent' });
        await expect(warning).toBeVisible();
        await expect(chip).toHaveText('gpt-6 High');
        await expect(field).toHaveValue('Use the selected model.');
        expect(writes).toEqual([]);
        expect(agent.writes).toEqual([]);
        await send.click();
        await expect(warning).toHaveCount(0);
      }
      await expect.poll(() => agent.writes.length).toBe(1);
      expect(agent.writes[0]?.body.input).toBe('Use the selected model.');
      await expect(field).toHaveValue('');
      if (availability === 'available') expect(writes).toEqual([{ ...settings, model: fast.id }]);
      expect(agent.errors).toEqual([]);
    } finally {
      release();
      await agent.close(page);
    }
  });
}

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
    pending: false,
  };
  let reads = 0;
  const writes: unknown[] = [];
  let refreshRequested = false;
  let releaseRefresh!: () => void;
  const refresh = new Promise<void>((resolve) => {
    releaseRefresh = resolve;
  });
  await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', async (route) => {
    if (route.request().method() === 'PATCH') {
      const update = route.request().postDataJSON();
      writes.push(update);
      Object.assign(settings, update);
      return route.fulfill({ json: settings });
    }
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
  expect(writes).toEqual([]);
  await chip.click();
  const fast = model.getByRole('radio', { name: 'Fast model', exact: true });
  await fast.check();
  await expect(chip).toHaveText('Fast model High');
  const choice = { model: 'fast', reasoning_effort: 'high', permission_mode: 'guarded' };
  await expect.poll(() => writes).toEqual([choice]);
  await effort.press('ArrowLeft');
  await expect(chip).toHaveText('Fast model Medium');
  await expect.poll(() => writes).toEqual([choice, { ...choice, reasoning_effort: 'medium' }]);
  await expect(card.getByRole('button', { name: 'Reset to current settings' })).toBeDisabled();
  await expect(fast).toBeChecked();
  await expect(effort).toHaveAttribute('aria-valuetext', 'Medium');
  await expect(apply).toHaveCount(0);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
});

test('LOCAL Escape still closes the model dialog when saving disables the focused option', async ({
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
  const writes: unknown[] = [];
  await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', (route) => {
    if (route.request().method() !== 'PATCH') return route.fallback();
    writes.push(route.request().postDataJSON());
    if (writes.length === 1) return route.abort('connectionfailed');
    return route.fulfill({ json: { ...(writes[0] as object), pending: false } });
  });
  await page.goto('/agents/agt_contract');
  const chip = page.getByRole('button', { name: /^Model and reasoning effort:/ });
  await chip.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  const fast = dialog.getByRole('radio', { name: 'Fast model' });
  await expect(fast).toBeEnabled();
  await dialog.getByRole('radio', { name: 'GPT-6' }).press('ArrowDown');
  await expect(fast).toBeChecked();
  await expect(fast).toBeDisabled();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(chip).toBeFocused();
  await page.getByRole('button', { name: 'Retry settings update' }).click();
  await expect(page.getByRole('button', { name: 'Permission mode' })).toBeEnabled();
  expect(writes).toHaveLength(2);
  expect(writes[1]).toEqual(writes[0]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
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
