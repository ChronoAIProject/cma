import { expect, test, type Page, type Request } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';

const original = '  Unsent 草稿 🧪\n\tPreserve whitespace.  \n';
const field = (page: Page) => page.getByRole('textbox', { name: 'Message', exact: true });
const send = (page: Page) => page.getByRole('button', { name: 'Send message', exact: true });
const saved = (page: Page) =>
  page.evaluate(() =>
    sessionStorage.getItem(
      `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract'])}`,
    ),
  );
function settledReads(page: Page) {
  const pending = new Set<Request>();
  let changedAt = Date.now();
  const finished = (request: Request) => {
    if (pending.delete(request)) changedAt = Date.now();
  };
  page.on('request', (request) => {
    if (/^\/(api|auth)\//.test(new URL(request.url()).pathname)) {
      pending.add(request);
      changedAt = Date.now();
    }
  });
  page.on('response', (response) => {
    if (response.headers()['content-type']?.includes('text/event-stream'))
      finished(response.request());
  });
  page.on('requestfinished', finished);
  page.on('requestfailed', finished);
  // A quiet read boundary excludes live SSE bodies, while allowing chained React reads to start.
  return () => expect.poll(() => pending.size === 0 && Date.now() - changedAt >= 500).toBe(true);
}
function clean(fixture: LocalAgentV2) {
  expect(fixture.errors).toEqual([]);
  expect(fixture.boundary.errors).toEqual([]);
  expect(fixture.boundary.unexpected).toEqual([]);
  expect(fixture.boundary.writes).toEqual([]);
}

for (const sameAgent of [false, true]) {
  test(`LOCAL shared access preserves independent drafts and clears prior personal access; same Agent=${sameAgent}`, async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(60_000);
    const fixture = new LocalAgentV2();
    fixture.enabled = false;
    const personal = fixture.boundary.agent;
    const sharedId = sameAgent ? personal.id : 'agt_shared';
    const otherText = '  Another owned Agent draft\n🧪  ';
    const drafts = () =>
      page.evaluate(() =>
        Object.keys(sessionStorage)
          .filter((key) => key.startsWith('cma:agent-draft:'))
          .map(
            (key) => JSON.parse(sessionStorage.getItem(key)!) as { agentId: string; text: string },
          )
          .map(({ agentId, text }) => ({ agentId, text }))
          .sort((a, b) => a.agentId.localeCompare(b.agentId)),
      );
    try {
      await fixture.route(page, baseURL!);
      await page.route('**/api/v1/agents/*/channel-usage', (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({
          json: {
            agent_id: new URL(route.request().url()).pathname.split('/')[4],
            channel_usage: {
              active: false,
              has_history: false,
              first_used_at: null,
              last_used_at: null,
            },
          },
        });
      });
      await page.route('**/api/v1/agents/provenance?*', (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({ json: { items: [] } });
      });
      await page.route(`**/api/v2/agents/${sharedId}/events/head`, (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({
          status: 503,
          json: { code: 'unavailable', detail: 'Optional live head unavailable.' },
        });
      });
      const settled = settledReads(page);
      await page.goto(`/agents/${personal.id}`);
      await field(page).fill(original);
      await settled();
      fixture.boundary.agent = { ...personal, id: 'agt_other' };
      await page.goto('/agents/agt_other');
      await field(page).fill(otherText);
      await settled();
      const before = await drafts();
      expect(before).toEqual([
        { agentId: personal.id, text: original },
        { agentId: 'agt_other', text: otherText },
      ]);
      fixture.boundary.agent = { ...personal, id: sharedId };
      await page.route(`**/api/v1/agents/${sharedId}`, (route) => {
        if (route.request().method() !== 'GET') return route.fallback();
        return route.fulfill({
          json: {
            ...personal,
            access: 'shared',
            id: sharedId,
            title: 'Legitimate shared Agent',
          },
        });
      });
      await page.route(`**/api/v1/resource-access/agent/${sharedId}`, (route) =>
        route.fulfill({
          json: {
            capabilities: ['view_details', 'view_history'],
            owner: { kind: 'person', is_current_person: false },
            policy_revision: 1,
            revalidate_at: null,
            shared_by: {
              subject: 'another-owner',
              display_name: 'Another Owner',
              avatar_url: null,
            },
          },
        }),
      );
      await page.goto(`/agents/${sharedId}`);
      await expect(page.getByRole('heading', { name: 'Legitimate shared Agent' })).toBeVisible();
      await expect(page.getByText('View-only access', { exact: false })).toBeVisible();
      await expect(field(page)).not.toBeVisible();
      expect(await drafts()).toEqual(sameAgent ? [] : before);
      await settled();
      await page.reload();
      await expect(page.getByRole('heading', { name: 'Legitimate shared Agent' })).toBeVisible();
      expect(await drafts()).toEqual(sameAgent ? [] : before);
      await settled();
      await page.unroute(`**/api/v1/agents/${sharedId}`);
      await page.unroute(`**/api/v1/resource-access/agent/${sharedId}`);
      for (const [id, text] of [
        [personal.id, original],
        ['agt_other', otherText],
      ]) {
        fixture.boundary.agent = { ...personal, id: id! };
        await page.goto(`/agents/${id}`);
        await expect(field(page)).toHaveValue(sameAgent ? '' : text!);
        await settled();
        await page.reload();
        await expect(field(page)).toHaveValue(sameAgent ? '' : text!);
        await settled();
      }
      expect(fixture.writes).toEqual([]);
      clean(fixture);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL exact draft survives actual reload, list/reopen and reconnect without command writes', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  try {
    await fixture.route(page, baseURL!);
    const settled = settledReads(page);
    await page.goto('/agents/agt_contract');
    await field(page).fill(original);
    await settled();
    await page.reload();
    await expect(field(page)).toHaveValue(original);
    await settled();
    expect(fixture.boundary.errors, 'before opening the list').toEqual([]);
    await page.goto('/agent-manager');
    await settled();
    await page.goto('/agents/agt_contract');
    await expect(field(page)).toHaveValue(original);
    await settled();
    const tails = () =>
      fixture.reads.filter((path) => path.startsWith('/api/v2/agents/agt_contract/events?')).length;
    expect(fixture.boundary.errors, 'before reconnecting').toEqual([]);
    const beforeReconnect = tails();
    fixture.endTails();
    await expect.poll(tails).toBeGreaterThan(beforeReconnect);
    await expect(send(page)).toBeEnabled();
    await expect(field(page)).toHaveValue(original);
    await settled();
    await page.reload();
    await expect(field(page)).toHaveValue(original);
    expect(fixture.writes).toEqual([]);
    await settled();
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL uploaded references survive reload while unfinished files require removal or reselection', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  let uploads = 0;
  const id = `att_${'a'.repeat(64)}`;
  const path = `/home/attachments/agt_contract/${id}/notes.txt`;
  try {
    await fixture.route(page, baseURL!);
    const settled = settledReads(page);
    await page.route('**/api/v1/agents/agt_contract/attachments?*', (route) => {
      uploads++;
      return uploads === 1
        ? route.fulfill({
            status: 201,
            json: {
              id,
              agent_id: 'agt_contract',
              name: 'notes.txt',
              path,
              size_bytes: 3,
              media_type: 'text/plain',
              sha256: 'b'.repeat(64),
            },
          })
        : route.fulfill({ status: 503, json: { message: 'Temporarily unavailable' } });
    });
    await page.goto('/agents/agt_contract');
    await field(page).fill(original);
    const picker = page.getByLabel('Choose attachments', { exact: true });
    const attachments = page.getByRole('list', { name: 'Attachments' });
    await expect(picker).toBeEnabled();
    await picker.setInputFiles({
      name: 'notes.txt',
      mimeType: 'text/plain',
      buffer: Buffer.from('abc'),
    });
    await expect(attachments).toContainText('Ready');
    const before = JSON.parse((await saved(page))!);
    await settled();
    await page.reload();
    await expect(field(page)).toHaveValue(original);
    await expect(attachments.getByText('notes.txt', { exact: true })).toBeVisible();
    await expect(attachments.getByText('Ready', { exact: true })).toBeVisible();
    expect(JSON.parse((await saved(page))!).attachments).toEqual(before.attachments);
    expect(uploads).toBe(1);
    await expect(picker).toBeEnabled();
    await picker.setInputFiles({
      name: 'unfinished.txt',
      mimeType: 'text/plain',
      buffer: Buffer.from('new'),
    });
    await expect.poll(() => uploads).toBe(2);
    await settled();
    await page.reload();
    await expect(field(page)).toHaveValue(original);
    await expect(
      attachments.getByText('Reselect this file or remove it before sending.', { exact: true }),
    ).toBeVisible();
    await expect(send(page)).toBeDisabled();
    expect(uploads).toBe(2);
    expect(fixture.writes).toEqual([]);
    await page.getByRole('button', { name: 'Remove unfinished.txt', exact: true }).click();
    await send(page).click();
    await expect.poll(() => fixture.writes.length).toBe(1);
    expect(fixture.writes[0]!.body.input).toContain(path);
    await expect.poll(() => saved(page)).toBeNull();
    await settled();
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL reselects an interrupted attachment in its original slot at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      const names = ['first.txt', 'interrupted.txt', 'last.txt'];
      const paths = names.map(
        (name, index) => `/home/attachments/agt_contract/att_${String(index).repeat(64)}/${name}`,
      );
      const file = (name: string) => ({
        name,
        mimeType: 'text/plain',
        buffer: Buffer.from('abc'),
      });
      const interrupted = names[1]!;
      const uploads: { name: string; key: string | undefined }[] = [];
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        const settled = settledReads(page);
        await page.route('**/api/v1/agents/agt_contract/attachments?*', (route) => {
          const request = route.request();
          const name = new URL(request.url()).searchParams.get('name')!;
          const index = names.indexOf(name);
          expect(index).toBeGreaterThanOrEqual(0);
          const firstAttempt = !uploads.some((upload) => upload.name === name);
          uploads.push({ name, key: request.headers()['idempotency-key'] });
          // Leave the first request for this file pending until the browser reloads.
          if (name === interrupted && firstAttempt) return;
          return route.fulfill({
            status: 201,
            json: {
              id: `att_${String(index).repeat(64)}`,
              agent_id: 'agt_contract',
              name,
              path: paths[index],
              size_bytes: 3,
              media_type: 'text/plain',
              sha256: 'b'.repeat(64),
            },
          });
        });
        await page.goto('/agents/agt_contract');
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await field(page).fill(original);
        const picker = page.getByLabel('Choose attachments', { exact: true });
        const rows = page.getByRole('list', { name: 'Attachments' }).getByRole('listitem');
        const uploadStatuses = rows.getByText(/^(Ready|Uploading…)$/);
        await picker.setInputFiles(names.map(file));
        await expect(uploadStatuses).toHaveText(['Ready', 'Uploading…', 'Ready']);
        await expect(page.locator('[data-live-announcer] [aria-live="polite"]')).toContainText(
          'Uploading…',
        );
        await expect.poll(() => uploads.length).toBe(3);
        await page.reload();
        await expect(field(page)).toHaveValue(original);
        await expect(rows.nth(1)).toContainText('Reselect this file or remove it before sending.');
        await expect(send(page)).toBeDisabled();
        expect(uploads).toHaveLength(3);
        expect(fixture.writes).toEqual([]);

        const chooser = page.waitForEvent('filechooser');
        await page.getByRole('button', { name: 'Attach files', exact: true }).click();
        await (await chooser).setFiles(file(interrupted));
        await expect(uploadStatuses).toHaveText(['Ready', 'Ready', 'Ready']);
        for (const [index, name] of names.entries()) {
          await expect(rows.nth(index).getByText(name, { exact: true })).toBeVisible();
        }
        const replacement = uploads.filter(({ name }) => name === interrupted);
        expect(uploads).toHaveLength(4);
        expect(replacement[0]!.key).toBeTruthy();
        expect(replacement[1]!.key).toBe(replacement[0]!.key);
        await expect(field(page)).toHaveValue(original);
        await expect(send(page)).toBeEnabled();
        await send(page).click();
        await expect.poll(() => fixture.writes.length).toBe(1);
        const input = fixture.writes[0]!.body.input;
        expect(input).toContain(original.trim());
        for (const path of paths) expect(input).toContain(path);
        await expect.poll(() => saved(page)).toBeNull();
        await settled();
        clean(fixture);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const edit of [false, true]) {
  test(`LOCAL an unconfirmed message survives a reload and is found under its key; newer draft=${edit}`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    try {
      await fixture.route(page, baseURL!);
      const settled = settledReads(page);
      let uncertain = true;
      fixture.revealInputReceipt = false;
      await page.route('**/api/v2/agents/agt_contract/responses', (route) => {
        if (!uncertain || route.request().method() !== 'POST') return route.fallback();
        uncertain = false;
        const write = {
          path: '/api/v2/agents/agt_contract/responses',
          key: route.request().headers()['idempotency-key'],
          body: route.request().postDataJSON() as Record<string, unknown>,
        };
        fixture.writes.push(write);
        fixture.admitInput(write);
        return route.fulfill({ status: 502, json: { message: 'Response unavailable' } });
      });
      await page.goto('/agents/agt_contract');
      await field(page).fill(original);
      await send(page).click();
      const status = page.getByRole('region', { name: 'Message status' });
      const again = status.getByRole('button', { name: 'Try again', exact: true });
      await expect(again).toBeEnabled();
      expect(fixture.writes).toHaveLength(1);
      expect(await saved(page)).toBeNull();
      await settled();
      const lookups = fixture.receiptReads.length;
      await page.reload();
      await expect(field(page)).toHaveValue('');
      await expect(status).toContainText('Unsent 草稿 🧪');
      // The page looks it up once by itself. The next question is the one of the press.
      await expect.poll(() => fixture.receiptReads.length).toBe(lookups + 1);
      await expect(again).toBeEnabled();
      // The loading notice's exit frame can move the button between pointer-down and pointer-up.
      await expect(page.locator('.agent-surface__history-notice')).toHaveCount(0);
      expect(fixture.writes).toHaveLength(1);
      if (edit) await field(page).fill('A newer unsent draft');
      fixture.revealInputReceipt = true;
      await again.click();
      await expect(status).toHaveCount(0);
      await expect(field(page)).toHaveValue(edit ? 'A newer unsent draft' : '');
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.receiptReads).toHaveLength(lookups + 2);
      expect(fixture.receiptReads.at(-1)).toEqual({
        ...fixture.writes[0],
        path: `${fixture.writes[0]!.path}/receipt`,
      });
      await settled();
      await page.reload();
      await expect(field(page)).toHaveValue(edit ? 'A newer unsent draft' : '');
      expect(fixture.writes).toHaveLength(1);
      await settled();
      clean(fixture);
    } finally {
      await fixture.close(page);
    }
  });
}

test('LOCAL storage failure keeps current text and offers recovery actions', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  try {
    await fixture.route(page, baseURL!);
    const settled = settledReads(page);
    await page.addInitScript(() => {
      const set = Storage.prototype.setItem;
      Storage.prototype.setItem = function (key, value) {
        if (key.startsWith('cma:agent-draft:'))
          throw new DOMException('Full', 'QuotaExceededError');
        return set.call(this, key, value);
      };
    });
    await page.goto('/agents/agt_contract');
    await field(page).fill(original);
    await expect(field(page)).toHaveValue(original);
    await expect(
      page.getByRole('alert').filter({ hasText: 'Your draft was not saved to this browser.' }),
    ).toBeVisible();
    await expect(page.getByRole('button', { name: 'Retry draft storage' })).toBeVisible();
    expect(fixture.writes).toEqual([]);
    await settled();
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});

test('LOCAL incompatible draft recovery is explicit and never discards current edits on retry', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalAgentV2();
  try {
    await fixture.route(page, baseURL!);
    const settled = settledReads(page);
    await page.goto('/agents/agt_contract');
    await expect(field(page)).toBeVisible();
    await page.evaluate(() => {
      sessionStorage.removeItem('cma:agent-draft-owner');
      sessionStorage.setItem(
        `cma:agent-draft:${JSON.stringify([location.origin, 'local-owner', 'agt_contract'])}`,
        '{"version":0}',
      );
    });
    await settled();
    await page.reload();
    await expect(
      page.getByRole('alert').filter({ hasText: 'could not be recovered' }),
    ).toBeVisible();
    await field(page).fill(original);
    await page.getByRole('button', { name: 'Retry draft storage' }).click();
    await expect(field(page)).toHaveValue(original);
    await expect(send(page)).toBeDisabled();
    await page.getByRole('button', { name: 'Discard saved draft' }).click();
    await expect(send(page)).toBeEnabled();
    await settled();
    await page.reload();
    await expect(field(page)).toHaveValue(original);
    expect(fixture.writes).toEqual([]);
    await settled();
    clean(fixture);
  } finally {
    await fixture.close(page);
  }
});
