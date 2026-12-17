import { expect, it } from 'vitest';
import { teamChannel } from '../../../build/fixtures/eventGateway';
import { channelDraft, object } from '../channelForm/model';
import { initialRouting } from './contracts/routing';
import { previewChannelSave } from './compile';
import { configurationPreview, previewDraft, routingPreview } from './configurationPreview';
import { reconcileEntities } from './fieldRegistry';
import type { ChannelFormValues } from './types';

it('shows an edited safe routing limit in the compiled routing preview', () => {
  const original = { ...initialRouting(), max_targets: 2 };
  const baseline = { ...teamChannel, definition: { ...teamChannel.definition, routing: original } };
  const values: ChannelFormValues = {
    draft: channelDraft(baseline),
    credentials: {},
    routing: { ...original, max_targets: 3 },
  };
  const result = previewChannelSave({
    kind: 'routing',
    values,
    baseline,
    section: { kind: 'channel' },
    discovery: { status: 'legacy' },
    entities: reconcileEntities(values),
  });
  expect(result.valid).toBe(true);
  if (!result.valid) return;
  expect(object(result.body.routing).max_targets).toBe(3);
  expect(routingPreview(result.body.routing, { kind: 'channel' })).toHaveProperty('max_targets', 3);
});

it('shows the safe rule predicate which distinguishes two routing configurations', () => {
  const routing = {
    ...initialRouting(),
    rules: [{ id: 'rule_one', when: { event_types: ['orders*'] }, targets: ['default'] }],
  };
  const preview = routingPreview(routing, { kind: 'channel' });
  expect(preview).toHaveProperty('rules.0.when.event_types', ['orders*']);
});

it('shows a consumer reply display name in its selected-scope preview', () => {
  const definition = {
    ...teamChannel.definition,
    routing: {
      ...initialRouting(),
      default_consumer: { name: 'default', label: 'Review assistant' },
    },
  };
  expect(configurationPreview(definition, { kind: 'consumer', id: 'default' })).toHaveProperty(
    'label',
    'Review assistant',
  );
});

it('keeps opaque private sentinels and actual credential values outside the public preview', () => {
  const definition = {
    ...teamChannel.definition,
    credentials: { agent_key: 'synthetic-private-value' },
    profile: { environment: { vendor: 'synthetic-private-value' } },
    sources: [
      {
        type: 'telegram',
        bot_id: '42',
        admission: { type: 'all' },
        opaque: { unrelated: 'synthetic-private-value' },
      },
    ],
  };
  const serialized = JSON.stringify(configurationPreview(definition, { kind: 'channel' }));
  expect(serialized).not.toContain('synthetic-private-value');
  expect(serialized).toContain('42');
});

it('does not omit a dirty request solely because only its credential intent changed', () => {
  const definition = channelDraft(teamChannel);
  const saved = { draft: definition, routing: initialRouting(), credentials: {} };
  const values = { ...saved, credentials: { agent_key: 'synthetic-replacement-value' } };
  const scopes: string[] = [];
  const previews = previewDraft({ kind: 'consumer', id: 'default' }, values, saved, (kind) => {
    scopes.push(kind);
    return { valid: true, body: { name: 'Public draft' } };
  });
  expect(scopes).toEqual(['channel']);
  expect(previews).toHaveLength(1);
});

it('retains safe consumer policy and routing settings without projecting arbitrary nested payloads', () => {
  const privateValue = 'synthetic-private-value';
  const policy = {
    id: 'csm_example',
    name: 'reviewer',
    label: 'Review assistant',
    mentionable: false,
    non_human: null,
    reply: { auto_final: false, destination: 'default', opaque: privateValue },
    publish: { enabled: true, targets: ['default'], opaque: privateValue },
    profile: { environment: { vendor: privateValue } },
  };
  const routing = {
    ...initialRouting(),
    consumers: [policy],
    agent_events: { max_hops: 3, per_consumer_per_minute: 12, opaque: privateValue },
    addressing: { mentions: false, unknown_target_notice: true, opaque: privateValue },
    default_reply: {
      type: 'relay_conversation',
      source_id: 'relay_telegram',
      route_id: 'test-route',
    },
  };
  expect(routingPreview(routing, { kind: 'consumer', id: policy.id })).toMatchObject({
    label: policy.label,
    mentionable: false,
    non_human: null,
    reply: { auto_final: false, destination: 'default' },
    publish: { enabled: true, targets: ['default'] },
  });
  const preview = routingPreview(routing, { kind: 'channel' });
  expect(preview).toMatchObject({
    agent_events: { max_hops: 3, per_consumer_per_minute: 12 },
    addressing: { mentions: false, unknown_target_notice: true },
    default_reply: { route_id: 'test-route' },
  });
  expect(JSON.stringify(preview)).not.toContain(privateValue);
  expect(
    JSON.stringify(routingPreview(routing, { kind: 'consumer', id: policy.id })),
  ).not.toContain(privateValue);
});

it('counts only credential intent that can be submitted from the selected scope', () => {
  const saved = { draft: channelDraft(teamChannel), routing: initialRouting(), credentials: {} };
  const compile = () => ({ valid: true as const, body: {} });
  const values = { ...saved, credentials: { agent_key: 'synthetic-replacement' } };
  expect(previewDraft({ kind: 'channel' }, values, saved, compile)).toEqual([]);
  expect(previewDraft({ kind: 'consumer', id: 'csm_example' }, values, saved, compile)).toEqual([]);
  expect(previewDraft({ kind: 'consumer', id: 'default' }, values, saved, compile)).toMatchObject([
    { kind: 'channel', credentialChanges: true },
  ]);
  expect(
    previewDraft(
      { kind: 'channel' },
      { ...saved, credentials: { replace_hmac: true } },
      saved,
      compile,
    ),
  ).toMatchObject([{ kind: 'channel', credentialChanges: true }]);
  expect(
    previewDraft(
      { kind: 'channel' },
      { ...saved, credentials: { replace_hmac: false } },
      saved,
      compile,
    ),
  ).toEqual([]);
});
