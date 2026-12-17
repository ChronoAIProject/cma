import { expect, it } from 'vitest';
import { channelCapabilities, teamChannel } from '../../../build/fixtures/eventGateway';
import { channelDraft, defaultSource, newChannelDraft, object } from '../channelForm/model';
import { fixtureProfile } from '../channelForm/model.fixtures';
import type { Channel } from '../channelTypes';
import type { RelayDiscovery } from '../RelayCapabilities';
import { prepareChannelSave } from './compile';
import { nextSource, routeAddressability } from './contracts/sources';
import { replyLabelError, wildcardError, initialRouting } from './contracts/routing';
import { issueMessage, reconcileEntities, studioIssue, submissionIssue } from './fieldRegistry';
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
        { ...nativeTelegram, jwks_url: 'https://example.test/keys' },
        {
          type: 'future_variant',
          future: { setting: true, webhook_secret: 'reference-name' },
        },
      ],
      credentials: { agent_key: 'canned-private-value' },
      secrets: { channel_key: 'canned-private-value' },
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
    sources: [
      nativeTelegram,
      { type: 'future_variant', future: { setting: true, webhook_secret: 'reference-name' } },
    ],
    future: { nested: { enabled: true } },
  });
  expect(result.request.body).not.toMatch(
    /constructor|canned-private-value|credentials|created_at|jwks_url/,
  );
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
  const entities = reconcileEntities(form);
  const result = prepareChannelSave({
    kind: 'routing',
    baseline,
    values: form,
    discovery: legacy,
    section: { kind: 'consumer', id },
    entities,
  });
  expect(result.valid).toBe(false);
  if (!result.valid)
    expect(issueMessage(result.issues[0], entities)).toContain(
      id === 'default' ? '/routing/default_consumer/label:' : '/routing/consumers/0/label:',
    );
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

it.each(['create', 'rename', 'profile', 'producer', 'routing'] as const)(
  'preserves opaque provider and extension values in the %s write',
  (operation) => {
    const form = values();
    const extension = {
      credentials: { mode: 'inherited' },
      access_token: 'nonsecret-reference-name',
      secrets: { mode: 'by-reference' },
    };
    form.draft.profile = { ...object(form.draft.profile), environment: { vendor: extension } };
    form.draft.sources = [{ ...nativeTelegram, vendor: extension }];
    form.routing.vendor = extension;
    const baseline =
      operation === 'create'
        ? undefined
        : {
            ...teamChannel,
            definition: { ...form.draft, routing: form.routing } as Channel['definition'],
          };
    if (baseline) form.draft = { ...channelDraft(baseline), name: 'Renamed' };
    const result = prepareChannelSave({
      values: form,
      baseline,
      kind: operation === 'routing' ? 'routing' : 'channel',
      section:
        operation === 'profile'
          ? { kind: 'consumer', id: 'default' }
          : operation === 'producer'
            ? { kind: 'producer', index: 0 }
            : { kind: 'channel' },
      discovery: legacy,
    });
    expect(result.valid).toBe(true);
    if (!result.valid) return;
    const body = JSON.parse(result.request.body);
    if (operation === 'routing') expect(body.routing.vendor).toEqual(extension);
    else {
      expect(body.profile.environment.vendor).toEqual(extension);
      expect(body.sources[0].vendor).toEqual(extension);
    }
  },
);

it('maps a server-expanded managed admission error to the exact original field', () => {
  const form = values();
  form.draft.sources = [];
  form.draft.connection_ref = 'fixture-connection';
  form.draft.connection_admission = { type: 'allowlist', sender_ids: ['same', 'same'] };
  const keys = reconcileEntities(form);
  const result = prepareChannelSave({
    values: form,
    discovery: legacy,
    section: { kind: 'channel' },
    kind: 'channel',
    entities: keys,
  });
  expect(result.valid).toBe(true);
  if (!result.valid) return;
  const error = '/sources/0/admission/sender_ids/1: values must be unique';
  const issue = submissionIssue(error, result.request);
  expect(issueMessage(issue, keys)).toBe(
    '/connection_admission/sender_ids/1: values must be unique',
  );
  const replacement = { ...form, draft: { ...form.draft, connection_ref: 'another-connection' } };
  expect(issueMessage(issue, reconcileEntities(replacement, form, keys))).toBe(
    'values must be unique',
  );
});

it('retires a replaced bot identity without invalidating same-bot edits', () => {
  const before = values();
  const keys = reconcileEntities(before);
  const result = prepareChannelSave({
    values: before,
    discovery: legacy,
    section: { kind: 'channel' },
    kind: 'channel',
    entities: keys,
  });
  expect(result.valid).toBe(true);
  if (!result.valid) return;
  const error = studioIssue('/sources/0/bot_id: Source needs review', result.request.entities);
  const edit = {
    ...before,
    draft: { ...before.draft, sources: [{ ...nativeTelegram, bot_username: 'fixture_bot' }] },
  };
  expect(issueMessage(error, reconcileEntities(edit, before, keys))).toBe(
    '/sources/0/bot_id: Source needs review',
  );
  const replacement = {
    ...before,
    draft: { ...before.draft, sources: [{ ...nativeTelegram, bot_id: '99' }] },
  };
  expect(issueMessage(error, reconcileEntities(replacement, before, keys))).toBe(
    'Source needs review',
  );
});

it.each([' \t', '\u2003'] as const)('rejects whitespace-only existing-agent IDs', (agent_id) => {
  const form = values();
  form.draft.provider = { slug: 'cma_codex', target: { type: 'existing_agent', agent_id } };
  const result = create(form);
  expect(result).toMatchObject({
    valid: false,
    issues: [
      expect.objectContaining({
        field: expect.objectContaining({ field: '/provider/target/agent_id' }),
      }),
    ],
  });
});

it('rejects an interior wildcard on the concrete routing rule field', () => {
  const form = values();
  form.routing.rules = [
    { id: 'rule_one', when: { event_types: ['bad*middle'] }, targets: ['default'] },
  ];
  const keys = reconcileEntities(form);
  const result = prepareChannelSave({
    values: form,
    discovery: legacy,
    section: { kind: 'channel' },
    kind: 'routing',
    baseline: teamChannel,
    entities: keys,
  });
  expect(result.valid).toBe(false);
  if (!result.valid)
    expect(issueMessage(result.issues[0], keys)).toMatch(
      /^\/routing\/rules\/0\/when\/event_types\/0:/,
    );
});

it.each([
  [true, 'existing_agent', false],
  [true, 'profile', true],
  [false, 'existing_agent', true],
] as const)('checks changed replies for durable=%s and target=%s', (durable, type, valid) => {
  const form = values();
  const baseline = {
    ...teamChannel,
    definition: {
      ...form.draft,
      sources: [{ type: 'custom', auth: { type: 'nyxid_key', key_hashes: [] } }],
      partition: { version: 1, key: 'fixed' },
      provider: {
        slug: 'cma_codex',
        target: { type, ...(type === 'existing_agent' ? { agent_id: 'fixture-agent' } : {}) },
      },
      durable_custom_execution: durable,
    } as Channel['definition'],
  };
  form.draft = {
    ...channelDraft(baseline),
    reply: { ...object(baseline.definition.reply), auto_final: false },
  };
  const result = prepareChannelSave({
    values: form,
    discovery: legacy,
    section: { kind: 'channel' },
    kind: 'channel',
    baseline,
  });
  expect(result.valid).toBe(valid);
  if (!result.valid) expect(result.issues[0].field?.field).toBe('/reply/auto_final');
});

it.each([
  ready,
  { ...ready, authoring: { ...ready.authoring!, dynamic_sources_writes_enabled: false } },
  { status: 'failed' } as const,
])(
  'rejects mixed WhatsApp thread grouping in either source order with %j discovery',
  (discovery) => {
    const form = values();
    const whatsapp = {
      ...defaultSource('whatsapp'),
      app_id: '1',
      waba_id: '2',
      phone_number_id: '3',
    };
    for (const sources of [
      [nativeTelegram, whatsapp],
      [whatsapp, nativeTelegram],
    ]) {
      const baseline = { ...teamChannel, definition: { ...teamChannel.definition, sources } };
      form.draft = { ...channelDraft(baseline), partition: { version: 1, key: 'thread' } };
      const result = prepareChannelSave({
        values: form,
        baseline,
        kind: 'channel',
        section: { kind: 'channel' },
        discovery,
      });
      expect(result.valid).toBe(false);
      if (!result.valid)
        expect(result.issues).toContainEqual(
          expect.objectContaining({
            field: expect.objectContaining({ field: '/partition/key' }),
            message: expect.stringContaining('WhatsApp'),
          }),
        );
    }
  },
);

it('rejects fixed grouping combined with a custom override and preserves saved omission', () => {
  const form = values();
  const baseline = {
    ...teamChannel,
    definition: { ...teamChannel.definition, sources: [nativeTelegram] },
  };
  form.draft = {
    ...channelDraft(baseline),
    partition: { version: 1, key: 'fixed', custom_key: 'per_event' },
  };
  const save = () =>
    prepareChannelSave({
      values: form,
      baseline,
      kind: 'channel',
      section: { kind: 'channel' },
      discovery: ready,
    });
  const invalid = save();
  expect(invalid.valid).toBe(false);
  if (!invalid.valid) expect(invalid.issues[0].field?.field).toBe('/partition/custom_key');
  form.draft.partition = { version: 1, key: 'thread' };
  const restored = save();
  expect(restored.valid).toBe(true);
  if (restored.valid)
    expect(JSON.parse(restored.request.body).partition).toEqual(form.draft.partition);
});

it('accepts a native Telegram default reply while its source is attached', () => {
  const form = values();
  form.routing.default_reply = { type: 'telegram_chat', source_id: 'telegram', chat_id: '-123' };
  const baseline = {
    ...teamChannel,
    definition: { ...teamChannel.definition, sources: [nativeTelegram] },
  };
  const result = prepareChannelSave({
    values: form,
    baseline,
    kind: 'routing',
    section: { kind: 'channel' },
    discovery: legacy,
  });
  expect(result.valid).toBe(true);
  if (result.valid)
    expect(JSON.parse(result.request.body).routing.default_reply).toEqual(
      form.routing.default_reply,
    );
});
