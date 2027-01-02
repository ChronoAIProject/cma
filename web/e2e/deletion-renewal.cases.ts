import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { emulateHidden, heldResponse } from './fe-auth-reads.fixture';

function requestGate() {
  return { started: heldResponse(), release: heldResponse() };
}

async function openDeletion(
  page: Page,
  baseURL: string,
  target: 'agent' | 'sandbox',
  running = false,
) {
  const fixture = new LocalStartup();
  const status = running ? 'ready' : 'stopped';
  fixture.agent = { ...fixture.agent, status };
  fixture.workspace = {
    ...fixture.workspace,
    agents: fixture.workspace.agents.map((agent) => ({ ...agent, status })),
  };
  const route =
    target === 'agent' ? '/agents/' + fixture.agent.id : '/sandboxes/' + fixture.sandbox.id;
  const serverPath = '/api/v1' + route;
  const commands: string[] = [];
  const stop = requestGate();
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await fixture.route(page, baseURL);
  await page.route('**' + serverPath, async (request) => {
    if (request.request().method() !== 'DELETE') return request.fallback();
    commands.push('delete');
    return target === 'sandbox'
      ? request.fulfill({ status: 202, json: { ...fixture.sandbox, status: 'retiring' } })
      : request.fulfill({ status: 202, body: '' });
  });
  if (target === 'agent') {
    await page.route('**' + serverPath + '/stop', async (request) => {
      expect(request.request().method()).toBe('POST');
      commands.push('stop');
      stop.started.release();
      await stop.release.ready;
      await request.fulfill({ status: 202, body: '' });
    });
  }
  await page.goto(route);
  const more = page.getByRole('button', {
    name: target === 'agent' ? 'More Agent actions' : 'More actions',
    exact: true,
  });
  const remove = page.getByRole('menuitem', {
    name: target === 'agent' ? /^Delete task/ : /^Delete Sandbox/,
  });
  await expect(async () => {
    if (await page.getByRole('menu').isVisible()) await page.keyboard.press('Escape');
    await more.press('Enter', { timeout: 800 });
    await expect(remove).toBeEnabled({ timeout: 500 });
  }).toPass({ timeout: 5000 });
  await remove.press('Enter');
  const dialog = page.getByRole('dialog', {
    name: target === 'agent' ? 'Delete Agent' : 'Delete Sandbox',
    exact: true,
  });
  const confirm = dialog.getByRole('button', {
    name: target === 'sandbox' ? 'Request deletion' : running ? 'Stop and delete' : 'Delete Agent',
    exact: true,
  });
  await dialog.getByRole('checkbox').check();
  await expect(confirm).toBeEnabled();
  return { fixture, commands, dialog, confirm, more, stop, serverPath };
}

async function holdAccount(page: Page, result: 'success' | 'unavailable' = 'success') {
  const account = requestGate();
  await page.route(
    '**/auth/session',
    async (route) => {
      account.started.release();
      await account.release.ready;
      if (result === 'unavailable') {
        return route.fulfill({
          status: 503,
          json: { code: 'identity_unavailable', retryable: true },
        });
      }
      await route.fallback();
    },
    { times: 1 },
  );
  return account;
}

async function foreground(page: Page) {
  await emulateHidden(page, true);
  await emulateHidden(page, false);
}

async function center(button: Locator) {
  const rect = await button.boundingBox();
  if (!rect) throw new Error('The confirmation button has no viewport position');
  return { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
}

async function paint(page: Page) {
  await page.evaluate(
    () =>
      new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))),
  );
}

test('LOCAL deletion confirmation stays in place during sign-in renewal', async ({
  page,
  baseURL,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const { commands, confirm } = await openDeletion(page, baseURL!, 'sandbox');
  const dialog = page.getByRole('dialog', { name: 'Delete Sandbox', exact: true });
  const keep = dialog.getByRole('button', { name: 'Keep environment', exact: true });
  const checking = dialog.getByText('Checking your sign-in...', { exact: true });
  const positions = () =>
    Promise.all([dialog.boundingBox(), keep.boundingBox(), confirm.boundingBox()]);
  await expect(dialog.getByText('Preview of known resources;', { exact: false })).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  const normal = await positions();
  const account = await holdAccount(page);
  try {
    await foreground(page);
    await account.started.ready;
    await expect(checking).toBeVisible();
    await expect(confirm).toBeDisabled();
    expect(await positions()).toEqual(normal);
    account.release.release();
    await expect(confirm).toBeEnabled();
    await expect(checking).toHaveCount(0);
    expect(await positions()).toEqual(normal);
    expect(commands).toEqual([]);
  } finally {
    account.release.release();
  }
});

for (const { width, height } of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
  { width: 320, height: 568 },
]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Sandbox deletion keeps keyboard focus through sign-in renewal at ${width} ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: theme });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { fixture, commands, dialog, confirm, more } = await openDeletion(
        page,
        baseURL!,
        'sandbox',
      );
      const checking = dialog.getByText('Checking your sign-in...', { exact: true });
      await expect(dialog.getByText('Preview of known resources;', { exact: false })).toBeVisible();
      await dialog.getByRole('checkbox').focus();
      await page.keyboard.press('Tab');
      await expect(dialog.getByRole('button', { name: 'Keep environment' })).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(confirm).toBeFocused();
      await paint(page);
      if (width <= 390) {
        const clearance = await confirm.evaluate((button) => {
          const panel = button.closest('[role="dialog"]');
          if (!panel) throw new Error('Confirmation button is outside the dialog');
          return panel.getBoundingClientRect().bottom - button.getBoundingClientRect().bottom;
        });
        expect.soft(clearance).toBeGreaterThanOrEqual(4);
      }

      const failed = await holdAccount(page, 'unavailable');
      try {
        await foreground(page);
        await failed.started.ready;
        await expect(checking).toBeVisible();
        await expect(confirm).toBeDisabled();
        await expect.soft(confirm).toBeFocused({ timeout: 1000 });
        const retry = await holdAccount(page);
        // Exercise dismissal after sign-in succeeds but before the owner page returns.
        const access = width === 390 && theme === 'dark' ? requestGate() : undefined;
        if (access) {
          await page.route(
            '**/api/v1/resource-access/sandbox/' + fixture.sandbox.id,
            async (route) => {
              access.started.release();
              await access.release.ready;
              await route.fallback();
            },
          );
        }
        try {
          try {
            failed.release.release();
            await retry.started.ready;
            await expect(confirm).toBeDisabled();
            await expect.soft(confirm).toBeFocused({ timeout: 1000 });
          } finally {
            retry.release.release();
          }
          await expect(confirm).toBeEnabled();
          await expect.soft(confirm).toBeFocused({ timeout: 1000 });
          if (access) {
            await access.started.ready;
            await expect(page.locator('button[aria-label="More actions"]')).toHaveCount(0);
          }
          await page.keyboard.press('Escape');
          await expect(dialog).toBeHidden();
          if (access) await paint(page);
        } finally {
          access?.release.release();
        }
        await expect(more).toBeFocused();
        expect(commands).toEqual([]);
      } finally {
        failed.release.release();
      }
    });
  }
}

for (const target of ['agent', 'sandbox'] as const) {
  for (const input of ['Space', 'Enter', 'mouse', 'touch'] as const) {
    test(`LOCAL deletion renewal rejects a held ${input} press for ${target}`, async ({
      page,
      baseURL,
      browserName,
    }) => {
      test.skip(input === 'touch' && browserName !== 'chromium', 'Uses Chromium touch input.');
      const touch = input === 'touch' ? await page.context().newCDPSession(page) : undefined;
      if (touch) await touch.send('Emulation.setTouchEmulationEnabled', { enabled: true });
      const { commands, confirm } = await openDeletion(page, baseURL!, target);
      await confirm.focus();
      const account = await holdAccount(page);
      try {
        await foreground(page);
        await account.started.ready;
        await expect(confirm).toBeDisabled();
        await expect(confirm).toBeFocused();
        const point = await center(confirm);
        if (input === 'Space' || input === 'Enter') await page.keyboard.down(input);
        else if (input === 'mouse') {
          await page.mouse.move(point.x, point.y);
          await page.mouse.down();
        } else if (touch) {
          await touch.send('Input.dispatchTouchEvent', {
            type: 'touchStart',
            touchPoints: [point],
          });
        }
        account.release.release();
        await expect(confirm).toBeEnabled();
        await expect(confirm).toBeFocused();
        if (input === 'Enter') await page.keyboard.down(input);
        if (input === 'Space' || input === 'Enter') await page.keyboard.up(input);
        else if (input === 'mouse') await page.mouse.up();
        else if (touch)
          await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
        await paint(page);
        expect(commands).toEqual([]);
        await expect(confirm).toBeEnabled();
        if (input === 'Space' || input === 'Enter') {
          await confirm.press(input);
        } else if (touch) {
          await touch.send('Input.dispatchTouchEvent', {
            type: 'touchStart',
            touchPoints: [await center(confirm)],
          });
          await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
        } else {
          await confirm.click();
        }
        await expect.poll(() => commands).toEqual(['delete']);
      } finally {
        account.release.release();
      }
    });
  }
}

test('LOCAL deletion renewal requires a new press after a late Stop succeeds', async ({
  page,
  baseURL,
}) => {
  const { fixture, commands, confirm, stop, serverPath } = await openDeletion(
    page,
    baseURL!,
    'agent',
    true,
  );
  const account = await holdAccount(page);
  const progress = page.getByRole('dialog', { name: 'Deleting Agent', exact: true });
  const retry = progress.getByRole('button', { name: 'Delete Agent', exact: true });
  try {
    await confirm.click();
    await stop.started.ready;
    await foreground(page);
    await account.started.ready;
    await expect(progress.getByText('Checking your sign-in...', { exact: true })).toBeVisible();
    fixture.agent = { ...fixture.agent, status: 'stopped' };
    fixture.workspace = {
      ...fixture.workspace,
      agents: fixture.workspace.agents.map((agent) => ({ ...agent, status: 'stopped' })),
    };
    const observed = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === serverPath &&
        response.request().method() === 'GET' &&
        response.ok(),
    );
    account.release.release();
    await observed;
    const acknowledged = page.waitForResponse(
      (response) =>
        new URL(response.url()).pathname === serverPath + '/stop' && response.status() === 202,
    );
    stop.release.release();
    await acknowledged;
    await expect(retry).toBeEnabled();
    await paint(page);
    expect(commands).toEqual(['stop']);
    await retry.click();
    await expect.poll(() => commands).toEqual(['stop', 'delete']);
  } finally {
    account.release.release();
    stop.release.release();
  }
});
