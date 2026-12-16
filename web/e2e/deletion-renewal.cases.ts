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
    await more.click({ timeout: 800 });
    await expect(remove).toBeEnabled({ timeout: 500 });
  }).toPass({ timeout: 5000 });
  await remove.click();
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
  return { fixture, commands, confirm, stop, serverPath };
}

async function holdAccount(page: Page) {
  const account = requestGate();
  await page.route(
    '**/auth/session',
    async (route) => {
      account.started.release();
      await account.release.ready;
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
        if (target === 'agent') await expect(confirm).toBeFocused();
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
