import { SourceRequestSchema } from '@cma/client';
import type { cmaeg } from '@cma/client';
import { object, records, text, type Fields } from '../../channelForm/model';
import {
  modeUnavailable,
  nativeDiscordProviderUnavailable,
  nativeDiscordUnavailable,
  nativeLarkUnavailable,
  nativeWhatsappUnavailable,
  type RelayDiscovery,
} from '../../RelayCapabilities';
import { canonical, relayPlatforms, sourceLimit, duplicateSource, sourceDefaults } from './sources';
import type { SourceDraft } from '../types';

type GitHubApp = Pick<
  cmaeg.AppIntegration,
  'app_ref' | 'status' | 'display_name' | 'webhook_url'
> & {
  webhookCredentialPresent: boolean;
  installations: readonly { id: number; status: string; repositories: readonly number[] }[];
};

export type StudioCapabilities = Readonly<{
  gateway: RelayDiscovery;
  github?:
    | { status: 'loading' | 'unavailable' | 'unsupported' }
    | { status: 'supported'; apps: readonly GitHubApp[] };
  managedConnections?: readonly string[];
}>;

export type ConnectionChoice =
  | { type: Exclude<cmaeg.SourceRequest['type'], 'nyxid_relay'> | 'managed_telegram' }
  | { type: 'nyxid_relay'; platform: cmaeg.Platform };

type Availability = 'loading' | 'unavailable' | 'supported' | 'unsupported' | 'retained-only';

const choices: readonly ConnectionChoice[] = [
  { type: 'telegram' },
  { type: 'managed_telegram' },
  { type: 'discord' },
  { type: 'whatsapp' },
  { type: 'native_lark' },
  ...relayPlatforms.map((platform) => ({ type: 'nyxid_relay' as const, platform })),
  { type: 'custom' },
  { type: 'github' },
];

export function createSourceDraft(
  choice: ConnectionChoice,
  entity: SourceDraft['entity'],
): SourceDraft {
  if (choice.type === 'managed_telegram')
    return { kind: 'managed_telegram', entity, connectionRef: '' };
  const defaults = sourceDefaults(choice.type);
  return { kind: 'manual', entity, source: SourceRequestSchema({ ...defaults, ...choice }) };
}

function eligibleGitHubApps(capabilities: StudioCapabilities) {
  return capabilities.github?.status === 'supported'
    ? capabilities.github.apps.filter(
        (app) => app.status === 'verified' && app.webhookCredentialPresent,
      )
    : [];
}

export const githubSigningHeader = 'X-Hub-Signature-256';

export function githubWebhook(capabilities: StudioCapabilities, appRef: string) {
  const app = eligibleGitHubApps(capabilities).find((candidate) => candidate.app_ref === appRef);
  if (app && /^https:\/\//.test(app.webhook_url))
    return { url: app.webhook_url, signatureHeader: githubSigningHeader };
}

function unavailable(
  choice: ConnectionChoice,
  capabilities: StudioCapabilities,
  others: readonly Fields[],
  provider: string,
): { state: Exclude<Availability, 'supported' | 'retained-only'>; reason: string } | undefined {
  const { gateway, github } = capabilities;
  const pending =
    gateway.status === 'loading' || (choice.type === 'github' && github?.status === 'loading');
  if (pending) return { state: 'loading', reason: 'Checking availability…' };
  if (
    gateway.status === 'failed' ||
    (choice.type === 'github' && (!github || github.status === 'unavailable'))
  )
    return { state: 'unavailable', reason: 'Source availability could not be confirmed.' };

  let reason: string | undefined;
  switch (choice.type) {
    case 'managed_telegram':
      reason =
        gateway.managedTelegramSetup === true && !others.length
          ? undefined
          : 'Managed Telegram requires gateway support and its own channel.';
      break;
    case 'discord':
      reason =
        nativeDiscordUnavailable(gateway) ?? nativeDiscordProviderUnavailable(gateway, provider);
      break;
    case 'whatsapp':
      reason = nativeWhatsappUnavailable(gateway);
      break;
    case 'native_lark':
      reason = nativeLarkUnavailable(gateway);
      break;
    case 'nyxid_relay': {
      const modes = gateway.authoring?.platforms.find(
        ({ id }) => id === choice.platform,
      )?.verification_modes;
      if (modes)
        reason = modes.some(({ writes_enabled }) => writes_enabled)
          ? undefined
          : 'Relay writes are disabled.';
      else if (gateway.authoring || !['telegram', 'lark', 'feishu'].includes(choice.platform))
        reason =
          modeUnavailable(gateway, choice.platform, 'native_event') ??
          'This relay platform is unavailable.';
      break;
    }
    case 'github':
      if (
        gateway.authoring?.dynamic_sources_writes_enabled !== true ||
        !eligibleGitHubApps(capabilities).length
      )
        reason =
          'GitHub requires extended source writes and a verified App with a webhook credential.';
  }
  reason ??= others.some(({ type }) => type === 'managed_telegram')
    ? 'A managed connection owns this channel.'
    : others.length >= sourceLimit(gateway)
      ? `Channel source limit reached (${sourceLimit(gateway)}).`
      : duplicateSource(gateway, others, choice);
  return reason ? { state: 'unsupported', reason } : undefined;
}

function choiceFor(source: SourceDraft): Fields {
  return source.kind === 'managed_telegram'
    ? { type: 'managed_telegram' }
    : source.kind === 'manual'
      ? source.source
      : source.wire;
}

export function sourceCatalogue(
  capabilities: StudioCapabilities,
  sources: readonly SourceDraft[],
  provider: string,
  selection?: SourceDraft['entity'],
) {
  const others = sources.filter(({ entity }) => entity !== selection).map(choiceFor);
  const selected = sources.find(({ entity }) => entity === selection);
  const retained = selected && choiceFor(selected);
  return {
    used: sources.length,
    max: ['ready', 'legacy'].includes(capabilities.gateway.status)
      ? sourceLimit(capabilities.gateway)
      : undefined,
    choices: choices.map((choice) => {
      const blocked = unavailable(choice, capabilities, others, provider);
      const same =
        choice.type === retained?.type &&
        (choice.type !== 'nyxid_relay' || choice.platform === retained?.platform);
      const state: Availability =
        same && (blocked || selected?.kind === 'retained')
          ? 'retained-only'
          : (blocked?.state ?? 'supported');
      return {
        choice,
        state,
        reason:
          blocked?.reason ?? (state === 'retained-only' ? 'Saved source is read-only.' : undefined),
      };
    }),
  };
}

export function studioSourceIssue(
  draft: Fields,
  previous: Fields | undefined,
  capabilities: StudioCapabilities,
): string | undefined {
  const { gateway } = capabilities;
  const sources = records(draft.sources);
  if (draft.connection_ref) {
    if (draft.connection_ref === previous?.connection_ref) return;
    const blocked = unavailable({ type: 'managed_telegram' }, capabilities, sources, '');
    if (blocked || !capabilities.managedConnections?.includes(text(draft.connection_ref)))
      return `/connection_ref: ${blocked?.reason ?? 'Choose a ready managed connection.'}`;
    return;
  }
  if (!sources.length && !previous) return '/sources: Choose a source.';
  const saved = records(previous?.sources);
  for (const [index, source] of sources.entries()) {
    if (saved.some((old) => canonical(old) === canonical(source))) continue;
    const choice = choices.find(
      (option) =>
        option.type === source.type &&
        (option.type !== 'nyxid_relay' || option.platform === source.platform),
    );
    const path = `/sources/${index}`;
    if (!choice) return `${path}: Choose a supported source.`;
    const blocked = unavailable(
      choice,
      capabilities,
      sources.filter((_, i) => i !== index),
      text(object(draft.provider).slug),
    );
    if (blocked) return `${path}: ${blocked.reason}`;
    if (source.type === 'nyxid_relay') {
      for (const key of ['issuer', 'key_id'] as const)
        if (!text(source[key]).trim())
          return `${path}/${key}: Enter a relay ${key === 'issuer' ? 'issuer' : 'key ID'}.`;
    }
    if (source.type !== 'github') continue;
    const app = eligibleGitHubApps(capabilities).find(
      (candidate) => candidate.app_ref === source.app_ref,
    );
    if (!app) return `${path}/app_ref: Choose a verified GitHub App.`;
    const approved = new Set<number>();
    for (const key of ['installation_ids', 'repository_ids', 'deny_repository_ids'] as const) {
      const ids = source[key];
      if (key === 'deny_repository_ids' && ids === undefined) continue;
      if (!Array.isArray(ids) || (key !== 'deny_repository_ids' && ids.length === 0))
        return `${path}/${key}: Select authorized GitHub IDs.`;
      if (new Set(ids).size !== ids.length) return `${path}/${key}: Select unique IDs.`;
      for (const [position, id] of ids.entries()) {
        if (!Number.isSafeInteger(id) || id <= 0)
          return `${path}/${key}/${position}: Enter a positive safe integer.`;
        if (key === 'installation_ids') {
          const binding = app.installations.find(
            (item) => item.id === id && item.status === 'active',
          );
          if (!binding) return `${path}/${key}/${position}: Choose an approved installation.`;
          for (const repository of binding.repositories) approved.add(repository);
        } else if (!approved.has(id)) {
          return `${path}/${key}/${position}: Choose a repository authorized for the selected installations.`;
        }
      }
    }
    if (
      Array.isArray(source.deny_repository_ids) &&
      Array.isArray(source.repository_ids) &&
      source.deny_repository_ids.some((id) => (source.repository_ids as unknown[]).includes(id))
    )
      return `${path}/deny_repository_ids: An allowed repository cannot also be excluded.`;
    for (const [key, max] of [
      ['events', 32],
      ['actions', 64],
    ] as const) {
      const filters = source[key];
      if (
        !Array.isArray(filters) ||
        !filters.length ||
        filters.length > max ||
        new Set(filters).size !== filters.length ||
        filters.some((item) => typeof item !== 'string' || !item.trim())
      )
        return `${path}/${key}: Enter 1–${max} unique filters.`;
    }
  }
  if (sources.length > sourceLimit(gateway) && canonical(sources) !== canonical(saved))
    return `/sources: Channel source limit reached (${sourceLimit(gateway)}).`;
}
