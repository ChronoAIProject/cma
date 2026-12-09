import { type RuleIssue } from './issues';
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
} from './capabilities';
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

function verifiedGitHubApps(capabilities: StudioCapabilities) {
  return capabilities.github?.status === 'supported'
    ? capabilities.github.apps.filter(
        (app) => app.status === 'verified' && app.webhookCredentialPresent,
      )
    : [];
}

function approvedInstallations(app: GitHubApp) {
  return app.installations.filter(
    ({ status, repositories }) =>
      status === 'active' && repositories.some((id) => Number.isSafeInteger(id) && id > 0),
  );
}

export const githubSigningHeader = 'X-Hub-Signature-256';

export function githubWebhook(capabilities: StudioCapabilities, appRef: string) {
  const app = verifiedGitHubApps(capabilities).find((candidate) => candidate.app_ref === appRef);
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
        !verifiedGitHubApps(capabilities).length
      )
        reason =
          'GitHub requires extended source writes and a verified App with a webhook credential.';
      else if (!verifiedGitHubApps(capabilities).some((app) => approvedInstallations(app).length))
        return {
          state: 'unavailable',
          reason: 'Provide an active GitHub installation binding with authorized repositories.',
        };
      break;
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

export function studioSourceIssues(
  draft: Fields,
  previous: Fields | undefined,
  capabilities: StudioCapabilities,
  sourceType?: 'github',
): RuleIssue[] {
  const issues: RuleIssue[] = [];
  const { gateway } = capabilities;
  const sources = records(draft.sources);
  if (sourceType === 'github' && draft.connection_ref !== undefined) return issues;
  if (draft.connection_ref !== undefined) {
    if (draft.connection_ref === previous?.connection_ref) return issues;
    const blocked = unavailable({ type: 'managed_telegram' }, capabilities, sources, '');
    if (blocked || !capabilities.managedConnections?.includes(text(draft.connection_ref)))
      issues.push({
        path: '/connection_ref',
        message: blocked?.reason ?? 'Choose a ready managed connection.',
      });
    return issues;
  }
  if (!sources.length && !previous) return [{ path: '/sources', message: 'Choose a source.' }];
  const saved = records(previous?.sources);
  for (const [index, source] of sources.entries()) {
    if (sourceType && source.type !== sourceType) continue;
    if (saved.some((old) => canonical(old) === canonical(source))) continue;
    const choice = choices.find(
      (option) =>
        option.type === source.type &&
        (option.type !== 'nyxid_relay' || option.platform === source.platform),
    );
    const path = `/sources/${index}`;
    if (!choice) {
      issues.push({ path, message: 'Choose a supported source.' });
      continue;
    }
    const blocked = unavailable(
      choice,
      capabilities,
      sources.filter((_, i) => i !== index),
      text(object(draft.provider).slug),
    );
    if (blocked) issues.push({ path, message: blocked.reason });
    if (source.type === 'nyxid_relay') {
      for (const key of ['issuer', 'key_id'] as const)
        if (!text(source[key]).trim())
          issues.push({
            path: `${path}/${key}`,
            message: `Enter a relay ${key === 'issuer' ? 'issuer' : 'key ID'}.`,
          });
    }
    if (source.type === 'github') issues.push(...githubSourceIssues(source, path, capabilities));
  }
  if (
    !sourceType &&
    sources.length > sourceLimit(gateway) &&
    canonical(sources) !== canonical(saved)
  )
    issues.push({
      path: '/sources',
      message: `Channel source limit reached (${sourceLimit(gateway)}).`,
    });
  return issues;
}

function githubSourceIssues(source: Fields, path: string, capabilities: StudioCapabilities) {
  const issues: RuleIssue[] = [];
  const add = (field: string, message: string) =>
    issues.push({ path: `${path}/${field}`, message });
  const app = verifiedGitHubApps(capabilities).find(
    (candidate) => candidate.app_ref === source.app_ref,
  );
  if (!app) add('app_ref', 'Choose a verified GitHub App.');
  const bindings = app ? approvedInstallations(app) : [];
  const approved = new Set<number>();
  const allowedRepositories = new Set(
    Array.isArray(source.repository_ids) ? source.repository_ids : [],
  );
  for (const key of ['installation_ids', 'repository_ids', 'deny_repository_ids'] as const) {
    const ids = source[key];
    if (key === 'deny_repository_ids' && ids === undefined) continue;
    if (!Array.isArray(ids) || (key !== 'deny_repository_ids' && ids.length === 0)) {
      add(key, 'Select authorized GitHub IDs.');
      continue;
    }
    if (new Set(ids).size !== ids.length) add(key, 'Select unique IDs.');
    for (const [position, id] of ids.entries()) {
      const entry = `${key}/${position}`;
      if (!Number.isSafeInteger(id) || id <= 0) add(entry, 'Enter a positive safe integer.');
      else if (key === 'installation_ids') {
        const binding = bindings.find((item) => item.id === id);
        if (!binding) add(entry, 'Choose an approved installation.');
        else for (const repository of binding.repositories) approved.add(repository);
      } else if (!approved.has(id))
        add(entry, 'Choose a repository authorized for the selected installations.');
      else if (key === 'deny_repository_ids' && allowedRepositories.has(id))
        add(entry, 'An allowed repository cannot also be excluded.');
    }
  }
  const encoder = new TextEncoder();
  for (const [key, max] of [
    ['events', 32],
    ['actions', 64],
  ] as const) {
    const filters = source[key];
    if (
      !Array.isArray(filters) ||
      !filters.length ||
      filters.length > max ||
      new Set(filters).size !== filters.length
    ) {
      add(key, `Enter 1–${max} unique filters.`);
      continue;
    }
    filters.forEach((filter, index) => {
      if (typeof filter !== 'string' || !filter.trim() || encoder.encode(filter).length > 512)
        add(`${key}/${index}`, 'Enter a filter of 1–512 UTF-8 bytes.');
    });
  }
  if (
    source.prompt_template != null &&
    (typeof source.prompt_template !== 'string' ||
      encoder.encode(source.prompt_template).length > 8192)
  )
    add('prompt_template', 'Use at most 8,192 UTF-8 bytes.');
  return issues;
}
