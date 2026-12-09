import { expect, it } from 'vitest';
import { channelCapabilities, teamChannel } from '../../../build/fixtures/eventGateway';
import { channelDraft, defaultSource, newChannelDraft, object } from '../channelForm/model';
import { fixtureProfile } from '../channelForm/model.fixtures';
import type { RelayDiscovery } from '../RelayCapabilities';
import { prepareChannelSave } from './compile';
import { nextSource, routeAddressability } from './contracts/sources';
import { replyLabelError, wildcardError, initialRouting } from './contracts/routing';
import { issueMessage, reconcileEntities, studioIssue } from './fieldRegistry';
import type { ChannelFormValues } from './types';

const legacy = { status: 'legacy' } as const;
const ready: RelayDiscovery = {
  status: 'ready',
  authoring: { ...channelCapabilities.relay_authoring, dynamic_sources_writes_enabled: true },
};
const nativeTelegram = { ...defaultSource('telegram'), bot_id: '42' };
const values = (): ChannelFormValues => ({
  draft: {
    ...newChannelDraft('fixture-owner'),
    name: '  Example  ',
    profile: fixtureProfile('fixture-owner'),
    sources: [nativeTelegram],
  },
  credentials: { agent_key: 'example-agent-key' },
  routing: initialRouting(),
});

function create(form = values(), discovery = legacy as RelayDiscovery) {
  return prepareChannelSave({
    values: form,
    discovery,
    section: { kind: 'channel' },
    kind: 'channel',
  });
}

it('prepares exact immutable create bytes with normalized name and no routing', () => {
  const form = values();
  const result = create(form);
  expect(result.valid).toBe(true);
  if (!result.valid) return;
  const { request } = result;
  expect(JSON.parse(request.body)).toMatchObject({
    name: 'Example',
    record_id: request.record,
    credentials: { agent_key: form.credentials.agent_key },
    sources: [nativeTelegram],
  });
  expect(JSON.parse(request.body)).not.toHaveProperty('routing');
  expect(Object.isFrozen(request)).toBe(true);
  expect(Object.isFrozen(request.section)).toBe(true);
  expect(Object.isFrozen(request.entities)).toBe(true);
  form.draft.name = 'Edited';
  expect(JSON.parse(request.body).name).toBe('Example');
});

it('overlays a saved scope while preserving eligible unknown fields and removing private fields', () => {
  const baseline = {
    ...teamChannel,
    definition: {
      ...teamChannel.definition,
      sources: [
        nativeTelegram,
        {
          type: 'future_variant',
          future: { setting: true, webhook_secret: 'private-value' },
        },
      ],
      future: { nested: JSON.parse('{"enabled":true,"constructor":{"unsafe":true}}') },
    },
  };
  const result = prepareChannelSave({
    kind: 'channel',
    baseline,
    values: { ...values(), draft: { ...channelDraft(baseline), name: 'Updated', sources: [] } },
    section: { kind: 'channel' },
    discovery: legacy,
  });
  expect(result.valid).toBe(true);
  if (!result.valid) return;
  expect(JSON.parse(result.request.body)).toMatchObject({
    name: 'Updated',
    expected_version: baseline.version,
    sources: [nativeTelegram, { type: 'future_variant', future: { setting: true } }],
    future: { nested: { enabled: true } },
  });
  expect(result.request.body).not.toMatch(/constructor|webhook_secret|credentials|created_at/);
});

it('keeps the same attachment field when a preceding source is removed', () => {
  const custom = { ...defaultSource('custom'), attachments: { pointer: '', origins: [] } };
  const form = values();
  form.draft = { ...form.draft, sources: [nativeTelegram, custom] };
  const before = reconcileEntities(form);
  const issue = studioIssue(
    '/sources/1/attachments/pointer: Enter an attachment list path.',
    before,
  );
  const after = { ...form, draft: { ...form.draft, sources: [structuredClone(custom)] } };
  expect(issueMessage(issue, reconcileEntities(after, form, before))).toBe(
    '/sources/0/attachments/pointer: Enter an attachment list path.',
  );
  const removed = { ...form, draft: { ...form.draft, sources: [nativeTelegram] } };
  expect(issueMessage(issue, reconcileEntities(removed, form, before))).toBe(
    'Enter an attachment list path.',
  );
});

it('rejects a duplicate Discord source even when bypassing the choice menu', () => {
  const form = values();
  form.draft.sources = [
    { type: 'discord', bot_id: '41' },
    { type: 'discord', bot_id: '42' },
  ];
  expect(create(form, ready)).toMatchObject({
    valid: false,
    issues: expect.arrayContaining([
      expect.objectContaining({ message: expect.stringContaining('only one Direct Discord') }),
    ]),
  });
  expect(nextSource(legacy, [defaultSource('custom')], 'cma_codex')?.type).toBe('telegram');
});

it('refuses a retained Telegram-only sync sink when authoring a new definition', () => {
  const form = values();
  form.draft.reply = { auto_final: true, sinks: [{ type: 'sync' }] };
  expect(create(form)).toMatchObject({
    valid: false,
    issues: [
      expect.objectContaining({
        message: 'Synchronous response requires a Custom event producer.',
      }),
    ],
  });
});

it('preserves omitted custom grouping in the submitted definition', () => {
  const result = create();
  expect(result.valid).toBe(true);
  if (result.valid)
    expect(object(JSON.parse(result.request.body).partition)).not.toHaveProperty('custom_key');
});

it.each(['', '*middle', 'two**', '字'.repeat(171)])('rejects an invalid wildcard %s', (value) => {
  expect(wildcardError(value)).toBeDefined();
});

it.each(['*', 'urn:orders*', '字'.repeat(170) + 'ab'])('accepts valid wildcard %s', (value) => {
  expect(wildcardError(value)).toBeUndefined();
});

it.each(['default', 'csm_0123456789ab'])('validates the exact consumer label for %s', (id) => {
  const form = values();
  const label = '😀'.repeat(65);
  const initial = initialRouting();
  const defaultConsumer = { name: 'primary', ...(id === 'default' ? { label } : {}) };
  form.routing = {
    ...initial,
    default_consumer: defaultConsumer,
    consumers: id === 'default' ? [] : [{ id, name: 'secondary', label }],
  };
  const baseline = {
    ...teamChannel,
    definition: { ...teamChannel.definition, routing: form.routing },
  };
  const result = prepareChannelSave({
    kind: 'routing',
    baseline,
    values: form,
    discovery: legacy,
    section: { kind: 'consumer', id },
  });
  expect(result.valid).toBe(false);
  expect(replyLabelError('😀'.repeat(64))).toBeUndefined();
  expect(replyLabelError('example\u202e')).toBeDefined();
  expect(replyLabelError('example\u0000')).toBeDefined();
});

it('rejects a native Telegram reply targeting a relay-only channel', () => {
  const form = values();
  form.routing.default_reply = { type: 'telegram_chat', source_id: 'telegram', chat_id: '-123' };
  const result = prepareChannelSave({
    kind: 'routing',
    baseline: teamChannel,
    values: form,
    discovery: legacy,
    section: { kind: 'channel' },
  });
  expect(result).toMatchObject({
    valid: false,
    issues: [
      expect.objectContaining({ message: expect.stringContaining('Direct Telegram bot attached') }),
    ],
  });
});

it('distinguishes affirmative and inbound-only evidence from a route ID alone', () => {
  expect(routeAddressability()).toBe('unknown');
  expect(routeAddressability(false)).toBe('inbound-only');
  expect(routeAddressability(true)).toBe('addressable');
});
