import {
  modeUnavailable,
  nativeDiscordProviderUnavailable,
  nativeDiscordUnavailable,
  nativeLarkUnavailable,
  nativeWhatsappUnavailable,
  type RelayDiscovery,
} from '../../RelayCapabilities';
import { object, records, strings, text, type Fields } from '../../channelForm/model';

export function telegramMemberJoinGroupIds(source: Fields): string[] {
  const admission = object(source.admission);
  const chats = object(admission.chats);
  return admission.type === 'scoped' &&
    object(admission.senders).type === 'open' &&
    chats.type === 'allowlist' &&
    admission.groups === 'all'
    ? [
        ...new Set(
          strings(chats.ids).filter(
            (id) => /^-[1-9][0-9]{0,18}$/.test(id) && BigInt(id) >= -9223372036854775808n,
          ),
        ),
      ]
    : [];
}

export function telegramRelayJoinIdentityReady(source: Fields): boolean {
  return (
    source.platform === 'telegram' &&
    /^[1-9][0-9]{0,19}$/.test(text(source.bot_id)) &&
    strings(source.route_ids).some((id) => id.trim() !== '') &&
    source.trust_normalized !== true
  );
}

export function sourceDefaults(type: string): Fields {
  if (type === 'native_lark')
    return {
      type,
      separate_app: false,
      identity: { region: 'lark', app_id: '', tenant_key: '', bot_open_id: '' },
      admission: { type: 'allowlist', sender_ids: [] },
    };
  if (type === 'whatsapp')
    return { type, app_id: '', waba_id: '', phone_number_id: '', admission: { type: 'all' } };
  if (type === 'discord')
    return {
      type,
      bot_id: '',
      intents: 37377,
      admission: {
        type: 'scoped',
        senders: { type: 'open' },
        chats: { type: 'open' },
        groups: 'mention',
      },
    };
  if (type === 'telegram') return { type, bot_id: '', admission: { type: 'all' } };
  if (type === 'nyxid_relay')
    return {
      type,
      issuer: '',
      key_id: '',
      route_ids: [''],
      platform: 'telegram',
      admission: { type: 'all' },
    };
  if (type === 'github')
    return { type, app_ref: '', installation_ids: [], repository_ids: [], events: [], actions: [] };
  if (type === 'custom') return { type, auth: { type: 'hmac', key_id: '' } };
  throw new Error('Unknown source type.');
}

export const relayPlatforms = [
  'telegram',
  'lark',
  'feishu',
  'slack',
  'discord',
  'whatsapp',
] as const;

export function routeAddressability(acceptsInitiatedMessages?: boolean) {
  if (acceptsInitiatedMessages === undefined) return 'unknown';
  return acceptsInitiatedMessages ? 'addressable' : 'inbound-only';
}

const producerTypes = [
  { value: 'custom', label: 'Custom event' },
  { value: 'telegram', label: 'Direct Telegram bot' },
  { value: 'nyxid_relay', label: 'NyxID messaging connection' },
  { value: 'native_lark', label: 'Direct Lark / Feishu app' },
  { value: 'whatsapp', label: 'Direct WhatsApp Business' },
  { value: 'discord', label: 'Direct Discord bot' },
] as const;

const extended = (discovery: RelayDiscovery) =>
  discovery.authoring?.dynamic_sources_writes_enabled === true;
export const sourceLimit = (discovery: RelayDiscovery) => (extended(discovery) ? 8 : 4);
const variant = (discovery: RelayDiscovery, source: Fields) =>
  source.type === 'nyxid_relay' && extended(discovery)
    ? `nyxid_relay/${text(source.platform)}`
    : text(source.type);

export function duplicateSource(
  discovery: RelayDiscovery,
  sources: readonly Fields[],
  source: Fields,
) {
  if (!sources.some((other) => variant(discovery, other) === variant(discovery, source))) return;
  const label = producerTypes.find((option) => option.value === source.type)?.label ?? 'GitHub';
  return `A channel can have only one ${label} producer${source.type === 'nyxid_relay' && extended(discovery) ? ' per platform' : ''}.`;
}

export function sourceListIssue(discovery: RelayDiscovery, draft: Fields, previous?: Fields) {
  const sources = records(draft.sources);
  if (draft.connection_ref || canonical(sources) === canonical(previous?.sources)) return;
  if (sources.length > sourceLimit(discovery))
    return { path: '/sources', message: `Configure at most ${sourceLimit(discovery)} producers.` };
  for (const [index, source] of sources.entries()) {
    const message = duplicateSource(discovery, sources.slice(0, index), source);
    if (message) return { path: `/sources/${index}`, message };
  }
}

export function sourceChoices(
  discovery: RelayDiscovery,
  sources: readonly Fields[],
  provider: string,
  index?: number,
) {
  const others = sources.filter((_, i) => i !== index);
  const platforms = extended(discovery) ? relayPlatforms : ['telegram'];
  const gates: Record<string, string | undefined> = {
    native_lark: nativeLarkUnavailable(discovery),
    whatsapp: nativeWhatsappUnavailable(discovery),
    discord: nativeDiscordUnavailable(discovery),
  };
  return producerTypes
    .filter(({ value }) => !gates[value])
    .map((option) => {
      const source = sourceDefaults(option.value);
      const platform =
        option.value === 'nyxid_relay'
          ? platforms.find(
              (id) =>
                !duplicateSource(discovery, others, { ...source, platform: id }) &&
                (id === 'telegram' || !modeUnavailable(discovery, id, 'native_event')),
            )
          : undefined;
      if (platform) source.platform = platform;
      const unavailable =
        (option.value === 'discord'
          ? nativeDiscordProviderUnavailable(discovery, provider)
          : undefined) ?? duplicateSource(discovery, others, source);
      return { ...option, unavailable, source };
    });
}

export function nextSource(
  discovery: RelayDiscovery,
  sources: readonly Fields[],
  provider: string,
) {
  if (sources.length >= sourceLimit(discovery)) return;
  const choices = sourceChoices(discovery, sources, provider);
  return (
    choices.find(
      ({ value, unavailable }) => !unavailable && !sources.some((source) => source.type === value),
    ) ?? choices.find(({ unavailable }) => !unavailable)
  )?.source;
}

export function relayPlatformUnavailable(
  discovery: RelayDiscovery,
  others: readonly Fields[],
  platform: string,
) {
  if (discovery.authoring && !discovery.authoring.platforms.some(({ id }) => id === platform))
    return 'Not supported by this gateway.';
  return duplicateSource(discovery, others, { type: 'nyxid_relay', platform });
}

export function canonical(value: unknown): string {
  return JSON.stringify(value, (_key, item: unknown) =>
    item !== null && typeof item === 'object' && !Array.isArray(item)
      ? Object.fromEntries(Object.entries(item).sort(([a], [b]) => a.localeCompare(b)))
      : item,
  );
}
