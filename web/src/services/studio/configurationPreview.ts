import {
  object,
  records,
  routingProjection,
  selectedDraft,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import type { ChannelSelection } from '../channelTopology';
import { selectedConsumer } from './contracts/routing';
import type { previewChannelSave } from './compile';
import { canonical } from './contracts/sources';
import type { ChannelFormValues } from './types';

export type DraftPreview = readonly {
  kind: 'channel' | 'routing';
  result: ReturnType<typeof previewChannelSave>;
}[];

export function previewDraft(
  section: EditorSection,
  values: ChannelFormValues,
  saved: Partial<ChannelFormValues> | undefined,
  compile: (
    kind: 'channel' | 'routing',
    values: ChannelFormValues,
  ) => ReturnType<typeof previewChannelSave>,
): DraftPreview {
  const definition = object(saved?.draft);
  const routing = object(saved?.routing);
  const previews: DraftPreview[number][] = [];
  if (canonical(selectedDraft(definition, values.draft, section)) !== canonical(definition))
    previews.push({ kind: 'channel', result: compile('channel', values) });
  if (canonical(routingProjection(routing, values.routing, section)) !== canonical(routing))
    previews.push({ kind: 'routing', result: compile('routing', values) });
  return previews;
}

function isScalar(value: unknown) {
  return typeof value === 'string' || typeof value === 'boolean' || typeof value === 'number';
}

// Only named scalar fields and scalar arrays can enter the preview. An opaque
// object under an otherwise supported field cannot contribute nested values.
function fields(value: unknown, keys: readonly string[]): Fields {
  const input = object(value);
  return Object.fromEntries(
    keys.flatMap((key): [string, unknown][] => {
      const value = input[key];
      if (isScalar(value)) return [[key, value]];
      return Array.isArray(value) ? [[key, value.filter(isScalar)]] : [];
    }),
  );
}

function admissionPreview(value: unknown) {
  const admission = object(value);
  return {
    ...fields(admission, ['type', 'sender_ids', 'bot_messages', 'groups']),
    ...Object.fromEntries(
      ['chats', 'senders']
        .filter((name) => admission[name] != null)
        .map((name) => [name, fields(admission[name], ['type', 'ids'])]),
    ),
  };
}

function sourcePreview(value: unknown) {
  const source = object(value);
  return {
    ...fields(source, [
      'type',
      'platform',
      'bot_id',
      'bot_username',
      'route_ids',
      'app_ref',
      'installation_ids',
      'repository_ids',
      'deny_repository_ids',
      'events',
      'actions',
      'channel_posts',
      'message_events',
      'topic_lifecycle',
      'topic_creation',
      'member_join_chat_ids',
      'verify_raw_event',
      'trust_normalized',
      'intents',
      'thread_history',
      'thread_lifecycle',
      'conversation_history',
      'forms_enabled',
      'group_ids',
      'separate_app',
    ]),
    identity:
      source.identity == null
        ? undefined
        : fields(source.identity, ['region', 'app_id', 'bot_open_id']),
    authentication: fields(source.auth, ['type']).type,
    admission: source.admission == null ? undefined : admissionPreview(source.admission),
  };
}

function replyPreview(value: unknown) {
  const reply = object(value);
  return {
    ...fields(reply, ['auto_final', 'ack_after_ms']),
    sinks: Array.isArray(reply.sinks)
      ? records(reply.sinks).map((sink) => fields(sink, ['type']))
      : undefined,
    thread_contract:
      reply.thread_contract == null
        ? undefined
        : fields(reply.thread_contract, ['version', 'follow_chat_ids']),
  };
}

function consumerPreview(value: unknown) {
  const consumer = object(value);
  const provider = object(consumer.provider);
  const profile = object(consumer.profile);
  return {
    ...fields(consumer, ['id', 'name', 'enabled']),
    provider:
      consumer.provider == null
        ? undefined
        : {
            ...fields(provider, ['slug']),
            target: fields(provider.target, ['type', 'agent_id']),
          },
    profile:
      consumer.profile == null
        ? undefined
        : {
            metadata: fields(profile.metadata, ['name']),
            model: fields(profile.model, ['model', 'access', 'api_type', 'thinking_effort']),
            permission: fields(profile.permission, ['action_mode', 'service_scope']),
            ...fields(profile, ['queue_lifetime_seconds']),
          },
    reply: consumer.reply == null ? undefined : replyPreview(consumer.reply),
  };
}

function consumer(draft: Fields, id: string) {
  const { consumer } = selectedConsumer(object(draft.routing), { kind: 'consumer', id });
  return id === 'default'
    ? { ...consumer, provider: draft.provider, profile: draft.profile }
    : consumer;
}

export function configurationPreview(draft: Fields, selection: ChannelSelection) {
  if (selection.kind === 'producer') {
    const source = Array.isArray(draft.sources) ? draft.sources[selection.index] : undefined;
    return source === undefined ? undefined : sourcePreview(source);
  }
  if (selection.kind === 'consumer') {
    const selected = consumer(draft, selection.id);
    return selected === undefined ? undefined : consumerPreview(selected);
  }
  return {
    ...fields(draft, ['name', 'schema_version', 'connection_ref', 'durable_custom_execution']),
    sources: records(draft.sources).map(sourcePreview),
    partition: fields(draft.partition, ['version', 'key', 'custom_key']),
    connection_admission:
      draft.connection_admission == null ? undefined : admissionPreview(draft.connection_admission),
    ...consumerPreview(draft),
  };
}

export function routingPreview(value: unknown, selection: ChannelSelection) {
  const routing = object(value);
  if (selection.kind === 'consumer') return consumerPreview(consumer({ routing }, selection.id));
  return {
    ...fields(routing, ['default_targets']),
    default_reply: fields(routing.default_reply, ['type', 'source_id']),
    rules: records(routing.rules).map((rule) => fields(rule, ['id', 'name', 'targets'])),
  };
}
