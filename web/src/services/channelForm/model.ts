import { sourceDefaults as defaultSource } from '../studio/contracts/sources';
export { defaultSource };
import type { Channel } from '../ChannelEditor';
import { hmacIssues } from '../studio/contracts/credentials';
import { throwFirst, type RuleIssue } from '../studio/contracts/issues';

export type Fields = Record<string, unknown>;
export type EditorSection =
  { kind: 'channel' } | { kind: 'producer'; index: number } | { kind: 'consumer'; id: string };
export const object = (value: unknown): Fields =>
  value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as Fields) : {};
export const text = (value: unknown, fallback = ''): string =>
  typeof value === 'string' ? value : fallback;
export const strings = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string') : [];
export const records = (value: unknown): Fields[] =>
  Array.isArray(value) ? value.map(object) : [];
export function without(value: Fields, keys: readonly string[]): Fields {
  return Object.fromEntries(Object.entries(value).filter(([key]) => !keys.includes(key)));
}
export function optional(value: Fields, key: string, next: unknown): Fields {
  return next === undefined ? without(value, [key]) : { ...value, [key]: next };
}
function channelProfile(owner: string): Fields {
  return {
    schema_version: 1,
    metadata: {
      name: 'Channel agent',
      description: '',
      owner: { kind: 'human', subject: owner },
      provider: 'cma_codex',
    },
    model: {
      access: 'managed',
      service: 'chrono-llm-public',
      api_type: 'responses',
      thinking_effort: 'high',
    },
    permission: { action_mode: 'autonomous', service_scope: ['chrono-llm-public', 'ornn-api'] },
    context: { skills: [], system_prompt: '', mcp_servers: [] },
  };
}
const surroundingWhitespace = /^\p{White_Space}|\p{White_Space}$/u;
export function validChannelModel(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length > 0 &&
    !surroundingWhitespace.test(value) &&
    new TextEncoder().encode(value).length <= 512
  );
}
export function newChannelDraft(owner: string): Fields {
  return {
    schema_version: 1,
    name: '',
    profile: channelProfile(owner),
    provider: { slug: 'cma_codex' },
    sources: [defaultSource('nyxid_relay')],
    partition: { version: 1, key: 'conversation_and_sender' },
    reply: { auto_final: true, ack_after_ms: 1500, sinks: [{ type: 'source' }] },
  };
}
// The write contract excludes fields owned by the channel response and
// credential envelope. Provider-owned configuration below these paths is opaque.
function definitionFields(draft: Fields): Fields {
  return {
    ...without(draft, [
      'record_id',
      'creation',
      'owner',
      'profile_digest',
      'secrets',
      'credentials',
      'created_at',
      'version',
      'routing',
      'durable_custom_execution',
      'expected_version',
    ]),
    provider: without(object(draft.provider), ['binding_id', 'level']),
    ...(Array.isArray(draft.sources)
      ? { sources: records(draft.sources).map((source) => without(source, ['jwks_url'])) }
      : {}),
  };
}

export function channelDraft(channel: Channel): Fields {
  const fields = definitionFields(channel.definition);
  return { ...fields, provider: { ...object(fields.provider), slug: channel.provider.slug } };
}
/** A Custom producer verifies events with the shared HMAC list only under HMAC auth. */
export const customUsesHmac = (source: Fields): boolean =>
  source.type === 'custom' && object(source.auth).type === 'hmac';
/** Private drafts stay local until the matching producer is saved. */
export function producerCredentialKeys(source: Fields): readonly string[] {
  switch (source.type) {
    case 'native_lark':
      return ['native_lark'];
    case 'whatsapp':
      return ['whatsapp'];
    case 'discord':
      return ['discord_bot_token'];
    case 'telegram':
      return ['telegram_bot_token', 'telegram_webhook_secret'];
    case 'nyxid_relay':
      return ['channel_key'];
    case 'custom':
      return customUsesHmac(source) ? ['replace_hmac', 'hmac_secrets'] : [];
    default:
      return [];
  }
}
export function usesHmacCredentials(draft: Fields): boolean {
  return (
    (!draft.connection_ref && records(draft.sources).some(customUsesHmac)) ||
    records(object(draft.reply).sinks).some((sink) => sink.type === 'result_webhook')
  );
}
export function channelCredentials(values: Fields, draft: Fields, create: boolean): Fields {
  const keys = new Set([
    'agent_key',
    ...(!draft.connection_ref ? records(draft.sources).flatMap(producerCredentialKeys) : []),
    // The central channel editor retains explicit management of the shared HMAC list.
    ...(!create || usesHmacCredentials(draft) ? ['replace_hmac', 'hmac_secrets'] : []),
  ]);
  return Object.fromEntries(Object.entries(values).filter(([key]) => keys.has(key)));
}
export function projectCredentials(values: Fields, create: boolean) {
  const issues: RuleIssue[] = [];
  const patch: Fields = {};
  const nativeLark = object(values.native_lark);
  const nativeKeys = ['app_secret', 'encrypt_key', 'verification_token'];
  if (nativeKeys.some((key) => text(nativeLark[key]) !== '')) {
    if (nativeKeys.some((key) => text(nativeLark[key]) === ''))
      issues.push({
        path: '/credentials/native_lark',
        message: 'Enter all three Lark / Feishu credentials to replace the saved bundle.',
      });
    else if (nativeKeys.some((key) => !/^[!-~]{16,512}$/.test(text(nativeLark[key]))))
      issues.push({
        path: '/credentials/native_lark',
        message:
          'Lark / Feishu credentials must each contain 16–512 printable ASCII characters without spaces.',
      });
    patch.native_lark = Object.fromEntries(nativeKeys.map((key) => [key, text(nativeLark[key])]));
  }
  const whatsapp = object(values.whatsapp);
  const bundle = ['app_secret', 'access_token', 'verify_token'];
  if (bundle.some((key) => text(whatsapp[key]) !== '')) {
    if (bundle.some((key) => text(whatsapp[key]) === ''))
      issues.push({
        path: '/credentials/whatsapp',
        message: 'Enter all three WhatsApp credentials to replace the saved bundle.',
      });
    patch.whatsapp = Object.fromEntries(bundle.map((key) => [key, text(whatsapp[key])]));
  }
  for (const key of [
    'agent_key',
    'channel_key',
    'telegram_bot_token',
    'telegram_webhook_secret',
    'discord_bot_token',
  ]) {
    const value = text(values[key]);
    if (value !== '') patch[key] = value;
  }
  if (values.replace_hmac === true || (create && values.hmac_secrets !== undefined))
    patch.hmac_secrets = records(values.hmac_secrets).map((row) => ({
      key_id: text(row.key_id),
      secret: text(row.secret),
    }));
  if (create && !patch.agent_key)
    issues.push({ path: '/credentials/agent_key', message: 'Enter the provider agent key.' });
  return { issues, patch: create || Object.keys(patch).length ? patch : undefined };
}

export function credentialsPatch(values: Fields, create: boolean): Fields | undefined {
  const { patch, issues } = projectCredentials(values, create);
  throwFirst(issues);
  return patch;
}

export function projectChannelRequest(
  draft: Fields,
  credentials: Fields,
  channel?: Channel,
  record?: string,
): { body: Fields; issues: RuleIssue[] } {
  const selected = channelCredentials(credentials, draft, !channel);
  const { patch, issues } = projectCredentials(selected, !channel);
  issues.unshift(...hmacIssues(draft, selected, !channel, channel?.definition));
  if (!channel && draft.connection_ref !== undefined && !text(draft.connection_ref))
    issues.unshift({
      path: '/connection_ref',
      message: 'Choose a ready CMA-managed Telegram connection.',
    });
  const provider = object(draft.provider);
  const target = object(provider.target).type;
  const profile = object(draft.profile);
  const usesDefaultEnvironment =
    !channel &&
    provider.slug === 'cma_codex' &&
    (target === undefined || target === 'profile') &&
    profile.environment == null;
  const body = {
    ...definitionFields(draft),
    ...(usesDefaultEnvironment
      ? {
          profile: {
            ...profile,
            environment: {
              size: { cpu_cores: 1, memory_gib: 2 },
              workspace: { type: 'directory', name: 'workspace' },
            },
          },
        }
      : {}),
    ...(patch ? { credentials: patch } : {}),
    ...(channel ? { expected_version: channel.version } : { record_id: record }),
  };
  return { body, issues };
}

export function channelRequest(
  draft: Fields,
  credentials: Fields,
  channel?: Channel,
  record?: string,
): Fields {
  const { body, issues } = projectChannelRequest(draft, credentials, channel, record);
  throwFirst(issues);
  return body;
}

const channelKeys = ['name', 'connection_ref', 'connection_admission', 'partition', 'reply'];
export function routingProjection(base: Fields, draft: Fields, section: EditorSection): Fields {
  if (section.kind === 'channel')
    return { ...draft, default_consumer: base.default_consumer, consumers: base.consumers };
  if (section.kind !== 'consumer') return base;
  if (section.id === 'default') return { ...base, default_consumer: draft.default_consumer };
  const next = records(draft.consumers).find((v) => v.id === section.id);
  return {
    ...base,
    consumers: records(base.consumers).map((v) => (v.id === section.id && next ? next : v)),
  };
}

export function selectedDraft(base: Fields, draft: Fields, section: EditorSection): Fields {
  if (section.kind === 'producer') {
    const sources = Array.isArray(base.sources) ? [...base.sources] : [];
    const source = Array.isArray(draft.sources) ? draft.sources[section.index] : undefined;
    if (source !== undefined) sources[section.index] = source;
    return { ...base, sources };
  }
  const keys = section.kind === 'channel' ? channelKeys : ['profile', 'provider'];
  let selected = { ...base };
  for (const key of keys) selected = optional(selected, key, draft[key]);
  return selected;
}
/** Adopt confirmed server values for the saved node, retain other node drafts. */
export function confirmedDraft(
  draft: Fields,
  confirmed: Fields,
  section: EditorSection,
  submitted: Fields = {},
): Fields {
  const selected = selectedDraft(draft, confirmed, section);
  if (
    section.kind !== 'channel' ||
    !submitted.connection_ref ||
    submitted.connection_admission === undefined
  )
    return selected;
  // A connection-level admission override changes the saved producer too.
  // Adopt that field without discarding its other unsaved consent choices.
  return {
    ...selected,
    sources: records(selected.sources).map((source) => {
      const saved = records(confirmed.sources).find(
        (value) => value.type === 'telegram' && value.bot_id === source.bot_id,
      );
      return saved ? { ...source, admission: saved.admission } : source;
    }),
  };
}
