import {
  EventWorkerProfileSchema,
  type ChannelConfigurationView,
  type EventWorkerProfile,
  type RevisionReceipt,
  type RevisionRequest,
} from '../api-client/cmaeg/types';
import { object } from './channelForm/model';
import type { Channel } from './channelTypes';

export const isProfileDigest = (value: string) => /^sha256:[a-f0-9]{64}$/.test(value);
export const revisionFields = {
  prompt: '/context/system_prompt',
  skills: '/context/skills',
  model: '/model',
  scope: '/permission/service_scope',
} as const;

export function revisionProfile(
  channel: Channel,
  view: ChannelConfigurationView,
  subject: string,
): EventWorkerProfile | undefined {
  const revision = view.profile_revision;
  const owner = object(channel.definition.owner);
  const provider = channel.definition.provider;
  const target = provider?.target?.type;
  try {
    const profile = EventWorkerProfileSchema(channel.definition.profile);
    const affinity = object(profile.environment).session_affinity;
    if (
      owner.subject === subject &&
      profile.metadata.owner.subject === owner.subject &&
      profile.metadata.owner.kind === owner.kind &&
      profile.metadata.provider === 'cma_codex' &&
      channel.provider.slug === profile.metadata.provider &&
      provider?.slug === profile.metadata.provider &&
      (target === undefined || target === 'profile') &&
      (affinity === undefined || affinity === 'conversation') &&
      revision.consumer_id === 'default' &&
      revision.scope === 'future_partition_assignments' &&
      revision.requires_new_agent_key &&
      isProfileDigest(revision.profile_digest) &&
      channel.definition.profile_digest === revision.profile_digest &&
      Number.isSafeInteger(channel.version) &&
      channel.version > 0
    )
      return profile;
  } catch {
    // A legacy or malformed profile can still be inspected without offering writes.
    return undefined;
  }
  return undefined;
}

export type RevisionAction =
  | {
      kind: 'baseline';
      version: number;
      revision: number;
      digest: string;
    }
  | {
      kind: 'publish';
      body: RevisionRequest;
      revision: number;
      digest: string;
    };

export function matchesRevisionReceipt(
  action: RevisionAction,
  channelId: string,
  receipt: RevisionReceipt,
) {
  const baseline = action.kind === 'baseline';
  return (
    receipt.channel_id === channelId &&
    receipt.version > (baseline ? action.version : action.body.expected_version) &&
    receipt.profile_revision === action.revision + (baseline ? 0 : 1) &&
    receipt.baseline_complete &&
    isProfileDigest(receipt.profile_digest) &&
    (baseline ? receipt.profile_digest === action.digest : receipt.profile_digest !== action.digest)
  );
}
