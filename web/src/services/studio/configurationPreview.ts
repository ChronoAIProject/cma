import {
  object,
  projectCredentials,
  records,
  routingProjection,
  selectedDraft,
  strings,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import type { ChannelSelection } from '../channelTopology';
import { selectedConsumer } from './contracts/routing';
import { nodeCredentials } from './contracts/credentials';
import { validateAttachmentOrigin } from './contracts/fields';
import type { previewChannelSave } from './compile';
import { canonical } from './contracts/sources';
import type { ChannelFormValues } from './types';

export type DraftPreview = readonly {
  kind: 'channel' | 'routing';
  credentialChanges?: boolean;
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
  if (section.kind !== 'consumer' || section.id === 'default') {
    const next = selectedDraft(definition, values.draft, section);
    const credentials = projectCredentials(
      nodeCredentials(values.credentials, section, next),
      false,
    );
    const previous = projectCredentials(
      nodeCredentials(object(saved?.credentials), section, definition),
      false,
    );
    const credentialChanges = canonical(credentials.patch) !== canonical(previous.patch);
    if (canonical(next) !== canonical(definition) || credentialChanges)
      previews.push({ kind: 'channel', credentialChanges, result: compile('channel', values) });
  }
  if (canonical(routingProjection(routing, values.routing, section)) !== canonical(routing))
    previews.push({ kind: 'routing', result: compile('routing', values) });
  return previews;
}

function isScalar(value: unknown) {
  return (
    value === null ||
    typeof value === 'string' ||
    typeof value === 'boolean' ||
    typeof value === 'number'
  );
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
  const effects = object(source.lark_message_effects);
  const resourceKeys = ['user_service_id', 'catalog_service_id', 'app_id'];
  return {
    ...fields(source, [
      'type',
      'platform',
      'bot_id',
      'bot_username',
      'key_id',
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
      'app_id',
      'waba_id',
      'phone_number_id',
      'group_ids',
      'separate_app',
    ]),
    identity:
      source.identity == null
        ? undefined
        : fields(source.identity, ['region', 'app_id', 'bot_open_id']),
    authentication: fields(source.auth, ['type']).type,
    signing_key_id: fields(source.auth, ['key_id']).key_id,
    admission: source.admission == null ? undefined : admissionPreview(source.admission),
    attachments:
      source.attachments == null
        ? undefined
        : {
            ...fields(source.attachments, ['pointer']),
            origins: strings(object(source.attachments).origins).filter(
              (origin) => validateAttachmentOrigin(origin) === undefined,
            ),
          },
    lark_resources:
      source.lark_resources == null ? undefined : fields(source.lark_resources, resourceKeys),
    lark_message_effects:
      source.lark_message_effects == null
        ? undefined
        : {
            ...fields(effects, ['delete', 'reaction']),
            connection: fields(effects.connection, resourceKeys),
          },
  };
}

function replyPreview(value: unknown) {
  const reply = object(value);
  return {
    ...fields(reply, ['auto_final', 'ack_after_ms']),
    sinks: Array.isArray(reply.sinks)
      ? records(reply.sinks).map((sink) => fields(sink, ['type', 'hmac_key_id']))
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
  const context = object(profile.context);
  return {
    ...fields(consumer, ['id', 'name', 'label', 'enabled', 'mentionable', 'non_human']),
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
            metadata: fields(profile.metadata, ['name', 'provider']),
            model: fields(profile.model, [
              'model',
              'service',
              'access',
              'api_type',
              'thinking_effort',
            ]),
            permission: fields(profile.permission, ['action_mode', 'service_scope']),
            skills: Array.isArray(context.skills)
              ? records(context.skills).map((skill) => fields(skill, ['source', 'id', 'version']))
              : undefined,
            ...fields(profile, ['queue_lifetime_seconds']),
          },
    reply:
      consumer.reply == null
        ? undefined
        : {
            ...replyPreview(consumer.reply),
            ...fields(consumer.reply, ['destination']),
          },
    publish:
      consumer.publish == null ? undefined : fields(consumer.publish, ['enabled', 'targets']),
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
    routing: draft.routing == null ? undefined : routingPreview(draft.routing, selection),
    ...consumerPreview(draft),
  };
}

export function routingPreview(value: unknown, selection: ChannelSelection) {
  const routing = object(value);
  if (selection.kind === 'consumer') return consumerPreview(consumer({ routing }, selection.id));
  return {
    ...fields(routing, ['version', 'default_targets', 'max_targets', 'reply_label']),
    addressing:
      routing.addressing == null
        ? undefined
        : fields(routing.addressing, [
            'command',
            'event_field',
            'mentions',
            'unknown_target_notice',
          ]),
    agent_events:
      routing.agent_events == null
        ? undefined
        : fields(routing.agent_events, [
            'max_hops',
            'per_channel_per_minute',
            'per_consumer_per_minute',
          ]),
    default_reply:
      routing.default_reply === null
        ? null
        : fields(routing.default_reply, ['type', 'source_id', 'chat_id', 'thread_id', 'route_id']),
    rules: records(routing.rules).map((rule) => ({
      ...fields(rule, ['id', 'name', 'targets']),
      when:
        rule.when == null
          ? undefined
          : fields(rule.when, [
              'chats',
              'event_sources',
              'event_types',
              'kinds',
              'senders',
              'sources',
            ]),
    })),
  };
}
