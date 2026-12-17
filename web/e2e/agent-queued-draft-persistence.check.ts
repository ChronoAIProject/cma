import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

function activeQueue() {
  const fixture = new LocalAgentV2();
  fixture.queued.enabled = true;
  fixture.queued.admit('Original queued request');
  fixture.append(
    { type: 'turn_started', turn_sequence: 1 },
    { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
  );
  return fixture;
}

test('LOCAL reload restores separate queued edits as read-only cards', async ({
  page,
  baseURL,
}, info) => {
  const fixture = activeQueue();
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    const opener = page.getByRole('button', { name: 'Edit queued message content' });
    const editor = page.getByRole('textbox', { name: 'Queued message', exact: true });
    const cards = page.getByRole('region', { name: 'Retained message draft', exact: true });
    for (const text of ['  第一份\n  ', 'Second edit']) {
      await opener.press('Enter');
      await editor.fill(text);
      await page.reload();
      await expect(cards.filter({ hasText: text.trim() })).toBeVisible();
      await expect(editor).toHaveCount(0);
    }
    await expect(cards).toHaveCount(2);
    for (const width of [1440, 390]) {
      await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
      for (const theme of ['light', 'dark']) {
        await page.evaluate(
          (dark) => document.body.toggleAttribute('data-ds-dark-theme', dark),
          theme === 'dark',
        );
        await page.screenshot({ path: info.outputPath(`retained-reload-${width}-${theme}.png`) });
      }
    }
    const first = cards.filter({ hasText: '第一份' });
    await first.getByRole('button', { name: 'Copy draft' }).click();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('  第一份\n  ');
    await first.getByRole('button', { name: 'Dismiss' }).click();
    await page.reload();
    await expect(cards).toHaveCount(1);
    await expect(cards.getByRole('region', { name: 'Retained draft' })).toHaveText('Second edit');
    expect(fixture.writes).toEqual([]);
    expect(fixture.errors).toEqual([]);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL six retained edits leave room for the composer and failed saves warn before leaving', async ({
  page,
  baseURL,
}) => {
  const fixture = activeQueue();
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    const composer = page.getByRole('textbox', { name: 'Message', exact: true });
    const opener = page.getByRole('button', { name: 'Edit queued message content' });
    const editor = page.getByRole('textbox', { name: 'Queued message', exact: true });
    const cards = page.getByRole('region', { name: 'Retained message draft', exact: true });
    for (let count = 1; count <= 6; count++) {
      await opener.press('Enter');
      await editor.fill(`Keep edit ${count}`);
      await page.reload();
      await expect(cards).toHaveCount(count);
    }
    await composer.fill('Composer draft with six queued edits');
    await page.reload();
    await expect(composer).toHaveValue('Composer draft with six queued edits');
    await expect(cards).toHaveCount(6);

    await page.evaluate(() => {
      const set = Storage.prototype.setItem;
      const key = `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract'])}`;
      Storage.prototype.setItem = function (name, value) {
        if (name === key) throw new DOMException('Storage full', 'QuotaExceededError');
        set.call(this, name, value);
      };
      window.addEventListener('restore-test-storage', () => (Storage.prototype.setItem = set), {
        once: true,
      });
    });
    await composer.fill('New text still in memory');
    await expect(page.getByRole('button', { name: 'Retry draft storage' })).toBeVisible();
    expect(
      await page.evaluate(() =>
        window.dispatchEvent(new Event('beforeunload', { cancelable: true })),
      ),
    ).toBe(false);
    await page.evaluate(() =>
      window.dispatchEvent(new CustomEvent('cma:route-request', { detail: '/', cancelable: true })),
    );
    await expect(page.getByRole('dialog', { name: 'Leave this draft?' })).toBeVisible();
    await page.getByRole('button', { name: 'Stay' }).click();
    await expect(composer).toHaveValue('New text still in memory');
    await page.evaluate(() => window.dispatchEvent(new Event('restore-test-storage')));
    await page.getByRole('button', { name: 'Retry draft storage' }).click();
    await page.reload();
    await expect(composer).toHaveValue('New text still in memory');
    await expect(cards).toHaveCount(6);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL emptying an edit after a storage refusal does not restore its previous text', async ({
  page,
  baseURL,
}) => {
  const fixture = activeQueue();
  try {
    await fixture.route(page, baseURL!);
    await page.goto('/agents/agt_contract');
    await page.getByRole('button', { name: 'Edit queued message content' }).press('Enter');
    const editor = page.getByRole('textbox', { name: 'Queued message', exact: true });
    await editor.fill('Saved edit');
    await page.evaluate(() => {
      const set = Storage.prototype.setItem;
      Storage.prototype.setItem = function (key, value) {
        if (key.startsWith('cma:agent-draft:') && key.includes(',"queued",'))
          throw new DOMException('Storage full', 'QuotaExceededError');
        set.call(this, key, value);
      };
    });
    await editor.fill('Unsaved edit');
    await expect(page.getByText('Draft not saved', { exact: true })).toBeVisible();
    await editor.fill('');
    await expect(page.getByText('Draft not saved', { exact: true })).toHaveCount(0);
    await page.reload();
    await expect(page.getByRole('button', { name: 'Edit queued message content' })).toBeVisible();
    await expect(page.getByRole('region', { name: 'Retained message draft' })).toHaveCount(0);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL access-loss cleanup hides retained text across reload and retries deletion', async ({
  page,
  baseURL,
}) => {
  const fixture = activeQueue();
  let denied = false;
  const agentDraftKeys = () =>
    page.evaluate(() => {
      const prefix = `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract']).slice(0, -1)}`;
      return Object.keys(sessionStorage).filter((key) => key.startsWith(prefix));
    });
  try {
    await fixture.route(page, baseURL!);
    await page.route('**/api/v1/agents/agt_contract', (route) =>
      denied
        ? route.fulfill({ status: 403, json: { detail: 'Agent access denied' } })
        : route.fallback(),
    );
    await page.addInitScript(() => {
      const remove = Storage.prototype.removeItem;
      const prefix = `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract']).slice(0, -1)}`;
      Storage.prototype.removeItem = function (key) {
        if (key.startsWith(prefix) && sessionStorage.getItem('test-refuse-removal'))
          throw new DOMException('Storage unavailable', 'SecurityError');
        remove.call(this, key);
      };
    });
    await page.goto('/agents/agt_contract');
    const composer = page.getByRole('textbox', { name: 'Message', exact: true });
    const opener = page.getByRole('button', { name: 'Edit queued message content' });
    const cards = page.getByRole('region', { name: 'Retained message draft', exact: true });
    await composer.fill('Private composer');
    await opener.press('Enter');
    await page.getByRole('textbox', { name: 'Queued message', exact: true }).fill('Private edit');
    expect(await agentDraftKeys()).toHaveLength(2);

    await page.evaluate(() => sessionStorage.setItem('test-refuse-removal', '1'));
    denied = true;
    await page.reload();
    await expect.poll(agentDraftKeys).toHaveLength(3);
    await expect(composer).toHaveCount(0);
    await expect(cards).toHaveCount(0);

    denied = false;
    await page.reload();
    await expect(composer).toHaveValue('');
    await expect(opener).toBeVisible();
    await expect(cards).toHaveCount(0);
    expect(await agentDraftKeys()).toHaveLength(3);

    await page.evaluate(() => sessionStorage.removeItem('test-refuse-removal'));
    await expect.poll(agentDraftKeys).toHaveLength(0);
    await composer.fill('A new draft after access is restored');
    await page.reload();
    await expect(composer).toHaveValue('A new draft after access is restored');
    await expect(cards).toHaveCount(0);
  } finally {
    await fixture.close(page);
  }
});
