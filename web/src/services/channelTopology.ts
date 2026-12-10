import type { Channel } from './ChannelEditor';

export type ChannelSelection =
  | { kind: 'channel' }
  | { kind: 'toolsets' }
  | { kind: 'producer'; index: number; scope?: string }
  | { kind: 'consumer'; id: string };
export interface ChannelNode {
  key: string;
  selection: ChannelSelection;
  title: string;
  subtitle: string;
  detail: string;
  pending?: boolean;
  identity?: string;
}
export const object = (value: unknown): Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};
export const text = (value: unknown, fallback = 'Not configured'): string =>
  typeof value === 'string' && value.length > 0 ? value : fallback;
export const list = (value: unknown): readonly unknown[] => (Array.isArray(value) ? value : []);
export const words = (value: unknown, fallback = 'Not configured'): string =>
  text(value, fallback).replaceAll('_', ' ');
export const selectionKey = (selection: ChannelSelection): string =>
  selection.kind === 'producer'
    ? `producer-${selection.index}`
    : selection.kind === 'consumer'
      ? `consumer-${selection.id}`
      : selection.kind;
export function platformName(value: unknown): string {
  const known: Record<string, string> = {
    telegram: 'Telegram',
    whatsapp: 'WhatsApp',
    discord: 'Discord',
    lark: 'Lark',
    feishu: 'Feishu',
    slack: 'Slack',
  };
  return known[text(value)] ?? text(value, 'Relay');
}
export function routing(channel: Channel): Record<string, unknown> {
  return object(object(channel.definition).routing);
}
export function consumerConfig(channel: Channel, id: string): Record<string, unknown> {
  return id === 'default'
    ? {
        ...object(routing(channel).default_consumer),
        provider: channel.definition.provider,
        profile: channel.definition.profile,
      }
    : object(list(routing(channel).consumers).find((value) => object(value).id === id));
}
export function producerScope(channel: Channel, index: number): string | undefined {
  const value = channel.definition.sources[index];
  if (value === undefined) return undefined;
  const source = object(value);
  const identity = object(source.identity);
  const routes = list(source.route_ids).filter((route) => typeof route === 'string');
  return JSON.stringify([
    channel.definition.connection_ref,
    source.source_id,
    source.type,
    source.platform,
    source.bot_id,
    source.issuer,
    routes.sort(),
    identity.region,
    identity.app_id,
    identity.tenant_key,
    identity.bot_open_id,
    source.app_id,
    source.waba_id,
    source.phone_number_id,
    source.type === 'custom' ? object(source.auth).key_id : undefined,
    source.app_ref,
  ]);
}

export function currentSelection<T extends ChannelSelection>(
  channel: Channel,
  selection: T,
): T | { kind: 'channel' } {
  if (selection.kind !== 'producer' || selection.scope === undefined) return selection;
  const matches = channel.definition.sources.flatMap((_, index) =>
    producerScope(channel, index) === selection.scope ? [index] : [],
  );
  if (matches.length === 1 && matches[0] !== undefined) return { ...selection, index: matches[0] };
  return { kind: 'channel' };
}

export function producerLayoutChanged(previous: Channel, current: Channel): boolean {
  return previous.definition.sources.some(
    (_, index) => producerScope(previous, index) !== producerScope(current, index),
  );
}

export function channelNodes(channel: Channel) {
  const producers: ChannelNode[] = channel.definition.sources.map((value, index) => {
    const source = object(value);
    const relay = source.type === 'nyxid_relay';
    const selection: ChannelSelection = {
      kind: 'producer',
      index,
      scope: producerScope(channel, index),
    };
    if (source.type === 'github')
      return {
        key: `producer-${index}`,
        selection,
        identity: 'github',
        title: 'GitHub App',
        subtitle: 'Signed GitHub webhooks',
        detail: `${list(source.repository_ids).length} authorized repositories`,
      };
    if (source.type === 'native_lark') {
      const identity = object(source.identity);
      const platform = platformName(identity.region);
      return {
        key: `producer-${index}`,
        selection,
        identity: text(identity.region, ''),
        title: platform,
        subtitle: `Direct ${platform} app`,
        detail: text(identity.app_id, 'App not reported'),
      };
    }
    return {
      key: `producer-${index}`,
      selection,
      identity: relay ? text(source.platform, '') : text(source.type, ''),
      title:
        source.type === 'custom'
          ? 'Custom events'
          : source.type === 'discord'
            ? 'Discord'
            : source.type === 'telegram'
              ? 'Telegram'
              : source.type === 'whatsapp'
                ? 'WhatsApp'
                : relay
                  ? platformName(source.platform)
                  : `Producer ${index + 1}`,
      subtitle: relay
        ? 'NyxID relay'
        : source.type === 'discord'
          ? 'Direct Discord bot'
          : source.type === 'telegram'
            ? 'Direct webhook'
            : source.type === 'whatsapp'
              ? 'Direct WhatsApp webhook'
              : source.type === 'custom'
                ? 'HTTP events'
                : 'Recorded source',
      detail: relay
        ? list(source.route_ids).length === 0
          ? 'No routes'
          : `${list(source.route_ids).length} ${list(source.route_ids).length === 1 ? 'route' : 'routes'}`
        : source.bot_username
          ? `@${text(source.bot_username).replace(/^@/, '')}`
          : source.type === 'custom'
            ? 'Authenticated ingress'
            : source.type === 'whatsapp'
              ? text(source.phone_number_id, 'Phone number not reported')
              : text(source.bot_id, 'Source configured'),
    };
  });
  const defaults = object(routing(channel).default_consumer);
  const consumers: ChannelNode[] = [
    {
      key: 'consumer-default',
      selection: { kind: 'consumer', id: 'default' },
      title: text(defaults.label, text(defaults.name, 'Default consumer')),
      subtitle: channel.provider.slug,
      detail: 'Default consumer',
      identity: providerIdentity(channel.provider.slug),
    },
    ...list(routing(channel).consumers).map((value): ChannelNode => {
      const consumer = object(value);
      const id = text(consumer.id, 'unknown');
      return {
        key: `consumer-${id}`,
        selection: { kind: 'consumer', id },
        title: text(consumer.label, text(consumer.name, id)),
        subtitle: text(object(consumer.provider).slug),
        identity: providerIdentity(text(object(consumer.provider).slug)),
        detail: consumer.pending === true ? 'Binding pending' : text(consumer.name, id),
        pending: consumer.pending === true,
      };
    }),
  ];
  const toolsets: ChannelNode = {
    key: 'toolsets',
    selection: { kind: 'toolsets' },
    identity: 'toolsets',
    title: 'Event tools',
    subtitle: 'Tools and channel setup',
    detail: 'Read and respond to events',
  };
  return { producers, consumers, toolsets };
}
function providerIdentity(slug: string): string | undefined {
  if (['cma', 'cma_codex', 'cma_agent', 'chronoai-managed-agent'].includes(slug)) return 'cma';
  if (slug === 'nyxbot' || slug.startsWith('nyxbot_') || slug.startsWith('nyxbot-'))
    return 'nyxbot';
  return undefined;
}
