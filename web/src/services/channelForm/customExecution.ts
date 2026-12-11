import { throwFirst, type RuleIssue } from '../studio/contracts/issues';
import type { RelayDiscovery } from '../studio/contracts/capabilities';
import { object, records, text, type Fields } from './model';

export function hasCustomSource(draft: Fields): boolean {
  return !draft.connection_ref && records(draft.sources).some((source) => source.type === 'custom');
}

export function customExecutionWaiting(discovery: RelayDiscovery, draft: Fields): boolean {
  return hasCustomSource(draft) && ['loading', 'failed'].includes(discovery.status);
}

export function customExecutionSelected(discovery: RelayDiscovery, draft: Fields): boolean {
  return (
    hasCustomSource(draft) &&
    discovery.status === 'ready' &&
    discovery.authoring?.custom_durable_execution_enabled === true &&
    discovery.authoring.response_recovery_providers?.includes(text(object(draft.provider).slug)) ===
      true
  );
}

export const automaticRepliesRequired =
  'Existing Agents require automatic final answers for durable Custom events.';

export function requiresAutomaticReplies(discovery: RelayDiscovery, draft: Fields): boolean {
  return (
    object(object(draft.provider).target).type === 'existing_agent' &&
    customExecutionSelected(discovery, draft)
  );
}

export function customExecutionIssue(
  discovery: RelayDiscovery,
  draft: Fields,
): RuleIssue | undefined {
  if (customExecutionWaiting(discovery, draft))
    return {
      path: '/sources',
      message: 'Check channel support before creating this channel. Your draft is retained.',
    };
  if (object(draft.reply).auto_final !== true && requiresAutomaticReplies(discovery, draft))
    return { path: '/reply/auto_final', message: automaticRepliesRequired };
}

/** Only submission creates the channel; discovery never admits or upgrades work. */
export function customExecutionRequest(discovery: RelayDiscovery, draft: Fields): Fields {
  const issue = customExecutionIssue(discovery, draft);
  if (issue) throwFirst([issue]);
  return customExecutionSelected(discovery, draft) ? { durable_custom_execution: true } : {};
}

export function customAttachmentDescription(draft: Fields, durable: boolean): string {
  const provider = object(draft.provider);
  if (object(provider.target).type === 'existing_agent')
    return durable && provider.slug === 'cma_codex'
      ? 'Supported images, files and transcripts are delivered to the agent.'
      : 'Text and audio excerpts are supported. Image and file delivery depends on this channel’s agent connection.';
  return 'Images and files require an agent with channel attachment tools. Text and audio excerpts are supported.';
}
