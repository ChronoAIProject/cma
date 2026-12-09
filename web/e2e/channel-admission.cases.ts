import { writeFileSync } from 'node:fs';
import { test, expect, type Page, type TestInfo } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../build/fixtures/eventGateway';
import type { Channel } from '../src/services/ChannelEditor';
import type { AdmissionPolicy } from '../src/api-client/cmaeg/types/channels';

const selectedAdmission = { type: 'allowlist', sender_ids: ['10001'] };
const scopedAdmission = {
  type: 'scoped',
  senders: { type: 'allowlist', ids: ['saved-sender-1001'] },
  chats: { type: 'allowlist', ids: ['saved-conversation-2002'] },
  groups: 'mention',
  bot_messages: 'deny',
} satisfies AdmissionPolicy;

async function savedChannel(
  page: Page,
  baseURL: string,
  options: { rejectUpdate?: boolean; admission?: AdmissionPolicy; width?: number } = {},
) {
  const { rejectUpdate = false, admission, width = 1440 } = options;
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  const channel: Channel = structuredClone({
    ...teamChannel,
    definition: {
      ...teamChannel.definition,
      sources: [
        {
          ...teamChannel.definition.sources[0],
          admission: admission ?? (rejectUpdate ? selectedAdmission : { type: 'all' }),
        },
        {
          ...teamChannel.definition.sources[2],
          admission: { type: 'allowlist', sender_ids: ['20002'] },
        },
      ],
    },
  });
  const original = structuredClone(channel);
  const writes: { body: Record<string, unknown>; key?: string }[] = [];
  const reads: Channel[] = [];
  await page.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.origin !== baseURL) return route.fallback();
    if (request.method() === 'GET') {
      if (url.pathname === '/auth/session') return route.fulfill({ json: cmaSession });
      if (url.pathname === '/api/v1/bots')
        return route.fulfill({ json: { items: [], next_after: null } });
      if (url.pathname === '/api/event-gateway/auth/session')
        return route.fulfill({ json: gatewaySession });
      if (url.pathname === '/api/event-gateway/v1/channel-capabilities')
        return route.fulfill({
          json: {
            ...channelCapabilities,
            relay_authoring: {
              ...channelCapabilities.relay_authoring,
              platforms: channelCapabilities.relay_authoring.platforms.map((platform) => ({
                ...platform,
                verification_modes: [
                  ...platform.verification_modes,
                  { id: 'native_event', writes_enabled: true },
                ],
              })),
            },
          },
        });
      if (url.pathname === '/api/event-gateway/v1/connections')
        return route.fulfill({ json: { items: [] } });
      if (url.pathname === '/api/event-gateway/v1/channels') {
        reads.push(structuredClone(channel));
        return route.fulfill({ json: { items: [channel], next_cursor: null } });
      }
      if (url.pathname.endsWith('/activity/stream'))
        return route.fulfill({ contentType: 'text/event-stream', body: ': local fixture\n\n' });
    }
    if (
      request.method() === 'PUT' &&
      url.pathname === `/api/event-gateway/v1/channels/${channel.channel_id}`
    ) {
      const body = request.postDataJSON() as Record<string, unknown>;
      writes.push({ body, key: request.headers()['idempotency-key'] });
      if (rejectUpdate)
        return route.fulfill({
          status: 400,
          json: { detail: '/sources/0/admission: this source requires an allowed sender' },
        });
      channel.definition = {
        ...channel.definition,
        sources: structuredClone(body.sources) as unknown[],
      };
      channel.version++;
      return route.fulfill({ json: channel });
    }
    if (!url.pathname.startsWith('/api/event-gateway/')) return route.fallback();
    boundary.unexpected.push(`${request.method()} ${url.pathname}`);
    return route.fulfill({ status: 404, json: { detail: 'Unexpected local request' } });
  });
  await page.setViewportSize({ width, height: 1000 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto('/event-gateway');
  const open = async () => {
    const row = page
      .getByRole('region', { name: 'Channels', exact: true })
      .getByRole('treeitem', { name: /^Team workspace/ });
    if (width <= 720 && !(await row.isVisible()))
      await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
    await row.click();
    await page
      .getByRole('region', { name: 'Delivery map' })
      .getByRole('button', { name: /^Producer: Telegram, NyxID relay/ })
      .click();
  };
  await open();
  return { boundary, channel, original, reads, writes, open };
}

async function readAdmission(page: Page, info: TestInfo, stage: string) {
  const admission = page
    .getByRole('complementary', { name: 'Telegram', exact: true })
    .getByRole('group', { name: 'Admission', exact: true });
  const policy = admission.getByRole('button', { name: 'Admission policy', exact: true });
  const sender = admission.getByLabel('Allowed sender IDs 1', { exact: true });
  await expect(policy).toHaveText('Allowed senders');
  await expect(sender).toBeVisible();
  await expect(sender).toHaveValue('10001');
  await expect(admission.getByRole('textbox')).toHaveCount(1);
  await policy.click();
  await expect(page.getByRole('option', { name: 'Allowed senders', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await page.keyboard.press('Escape');
  writeFileSync(info.outputPath(`${stage}.png`), await admission.screenshot(), { mode: 0o600 });
  writeFileSync(info.outputPath(`${stage}.aria.yml`), await admission.ariaSnapshot(), {
    mode: 0o600,
  });
  return { stage, policy: await policy.innerText(), sender: await sender.inputValue() };
}

function checkBoundary(boundary: LocalStartup) {
  expect(boundary.errors).toEqual([]);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
}

function checkWrite(
  { writes, original }: Awaited<ReturnType<typeof savedChannel>>,
  admission: Record<string, unknown>,
) {
  expect(writes).toHaveLength(1);
  expect(writes[0]?.key).toBeTruthy();
  const body = writes[0]!.body;
  expect(body.expected_version).toBe(original.version);
  expect(body).not.toHaveProperty('credentials');
  expect(body.sources).toEqual([
    { ...(original.definition.sources[0] as Record<string, unknown>), admission },
    original.definition.sources[1],
  ]);
  // Binding identities belong to the server and must not become update input.
  expect(body.provider).toEqual({ slug: original.provider.slug });
  for (const field of ['name', 'partition', 'reply'])
    expect(body[field]).toEqual(original.definition[field]);
}

export function registerChannelAdmissionCases() {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL ${width}px ${theme} saved trigger scope and scoped update`, async ({
        page,
        baseURL,
      }, info) => {
        if (!baseURL) throw new Error('Expected the local preview origin');
        await page.addInitScript(
          (appearance) => localStorage.setItem('cma:appearance', appearance),
          theme,
        );
        const fixture = await savedChannel(page, baseURL, { admission: scopedAdmission, width });
        const dialog = page.getByRole('complementary', { name: 'Telegram', exact: true });
        const summary = dialog.getByRole('region', { name: 'Who can trigger' });
        await expect(summary).toBeVisible();
        await expect(summary).toContainText(
          /quoted messages, threads, and authorized history can still include messages from senders outside the allowlist/i,
        );
        await expect(summary).toContainText('Both the sender and the conversation must match.');
        await expect(summary).toContainText(`Saved channel version ${fixture.original.version}.`);
        await expect(summary).toContainText('Live enforcement has not been verified');
        expect(
          await page.evaluate(() => getComputedStyle(document.documentElement).colorScheme),
        ).toBe(theme);
        await expect(summary).not.toContainText(scopedAdmission.senders.ids[0]!);
        const reveal = summary.getByRole('button', { name: 'Show full IDs' });
        await reveal.focus();
        await expect(reveal).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(summary).toContainText(scopedAdmission.senders.ids[0]!);
        await expect(summary).toContainText(scopedAdmission.chats.ids[0]!);
        expect(await summary.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
        await dialog.screenshot({
          path: info.outputPath(`trigger-scope-${width}-${theme}.png`),
          animations: 'disabled',
        });

        const edit = dialog.getByLabel('Senders IDs 1', { exact: true });
        await edit.fill('updated-sender-3003');
        await expect(summary).toContainText(scopedAdmission.senders.ids[0]!);
        await expect(summary).not.toContainText('updated-sender-3003');
        await dialog.getByRole('button', { name: 'Save producer', exact: true }).click();
        await expect(
          dialog.getByRole('status').filter({ hasText: 'Producer settings saved' }),
        ).toContainText(`channel version ${fixture.original.version + 1}`);
        await expect(summary).toContainText('updated-sender-3003');
        await expect(summary).toContainText(scopedAdmission.chats.ids[0]!);
        checkWrite(fixture, {
          ...scopedAdmission,
          senders: { type: 'allowlist', ids: ['updated-sender-3003'] },
        });
        checkBoundary(fixture.boundary);
      });
    }
  }
  test('LOCAL selected source admission stays visible after save, reopen and reload', async ({
    page,
    baseURL,
  }, info) => {
    const fixture = await savedChannel(page, baseURL!);
    const dialog = page.getByRole('complementary', { name: 'Telegram', exact: true });
    await dialog.getByRole('button', { name: 'Admission policy', exact: true }).click();
    await page.getByRole('option', { name: 'Allowed senders', exact: true }).click();
    await dialog.getByRole('button', { name: 'Add Allowed sender IDs', exact: true }).click();
    await dialog.getByLabel('Allowed sender IDs 1', { exact: true }).fill('10001');
    expect(fixture.writes).toHaveLength(0);
    await dialog.getByRole('button', { name: 'Save producer', exact: true }).click();
    await expect(dialog.getByText('Changes saved.', { exact: true })).toBeVisible();
    const readBack = [await readAdmission(page, info, 'saved')];
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await fixture.open();
    readBack.push(await readAdmission(page, info, 'reopened'));
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    const beforeReload = fixture.reads.length;
    await page.reload();
    await fixture.open();
    readBack.push(await readAdmission(page, info, 'reloaded'));
    expect(fixture.reads.length).toBeGreaterThan(beforeReload);
    expect(fixture.reads.at(-1)?.definition.sources[0]).toMatchObject({
      admission: selectedAdmission,
    });
    expect(fixture.reads.at(-1)?.version).toBe(fixture.original.version + 1);
    checkWrite(fixture, selectedAdmission);
    checkBoundary(fixture.boundary);
    writeFileSync(
      info.outputPath('read-back.json'),
      JSON.stringify({ writes: fixture.writes, reads: fixture.reads, readBack }, null, 2),
      { mode: 0o600 },
    );
  });

  test('LOCAL rejected source admission update keeps the saved rule after reload', async ({
    page,
    baseURL,
  }, info) => {
    const fixture = await savedChannel(page, baseURL!, { rejectUpdate: true });
    const dialog = page.getByRole('complementary', { name: 'Telegram', exact: true });
    const readBack = [await readAdmission(page, info, 'before-rejection')];
    await dialog.getByRole('button', { name: 'Admission policy', exact: true }).click();
    await page.getByRole('option', { name: 'All messages', exact: true }).click();
    await dialog.getByRole('button', { name: 'Save producer', exact: true }).click();
    await expect(dialog.getByRole('alert')).toContainText('this source requires an allowed sender');
    await expect(dialog.getByText('Changes saved.', { exact: true })).toHaveCount(0);
    await expect(dialog.getByRole('button', { name: 'Save producer', exact: true })).toBeEnabled();
    expect(fixture.channel).toEqual(fixture.original);
    writeFileSync(info.outputPath('rejected.aria.yml'), await dialog.ariaSnapshot(), {
      mode: 0o600,
    });
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    const beforeReload = fixture.reads.length;
    await page.reload();
    await fixture.open();
    readBack.push(await readAdmission(page, info, 'rejected-reloaded'));
    expect(fixture.reads.length).toBeGreaterThan(beforeReload);
    expect(fixture.reads.at(-1)).toEqual(fixture.original);
    checkWrite(fixture, { type: 'all' });
    checkBoundary(fixture.boundary);
    writeFileSync(
      info.outputPath('read-back.json'),
      JSON.stringify({ writes: fixture.writes, reads: fixture.reads, readBack }, null, 2),
      { mode: 0o600 },
    );
  });
}
