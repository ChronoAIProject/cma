import type { EventWorkerProfile, RevisionRequest } from '../../src/api-client/cmaeg/types';
import type { Channel } from '../../src/services/channelTypes';
import { localOwner, teamChannel } from './eventGateway';

export const oldDigest = `sha256:${'a'.repeat(64)}`;
export const newDigest = 'sha256:6f6634e298d510e4ba5ae75645e28f7374b1aa01f11cae5d73d443681ec48420';
export const channelProfile: EventWorkerProfile = {
  schema_version: 1,
  metadata: {
    name: 'Fixture profile',
    owner: { kind: 'human', subject: localOwner.subject },
    provider: 'cma_codex',
  },
  model: {
    model: 'fixture-model',
    service: 'fixture-model-service',
    access: 'managed',
    api_type: 'responses',
    thinking_effort: 'low',
  },
  permission: { action_mode: 'guarded', service_scope: ['fixture-model-service'] },
  context: {
    skills: [{ id: 'sample', source: 'ornn', version: '1' }],
    system_prompt: 'Original instructions',
    mcp_servers: [],
  },
};
export const revisionChannel: Channel = {
  ...teamChannel,
  definition: {
    ...teamChannel.definition,
    owner: channelProfile.metadata.owner,
    profile: channelProfile,
    profile_digest: oldDigest,
    creation: { ready: true },
    routing: undefined,
  },
};
export function configurationView(
  channel: Channel = revisionChannel,
  availability = 'ready',
  reasonCode = 'profile_revision_ready',
) {
  return {
    channel_id: channel.channel_id,
    record_id: channel.record_id,
    channel_version: channel.version,
    observed_at: '2026-01-01T09:00:00Z',
    sources: [],
    profile_revision: {
      consumer_id: 'default',
      scope: 'future_partition_assignments',
      availability,
      reason_code: reasonCode,
      current_revision: channel.version > 5 ? 2 : 1,
      profile_digest: channel.definition.profile_digest,
      baseline_complete: availability !== 'baseline_required',
      editable_fields: [
        '/context/system_prompt',
        '/context/skills',
        '/model',
        '/permission/service_scope',
      ],
      requires_new_agent_key: true,
      restrictions: availability === 'ready' ? [] : [reasonCode],
    },
  };
}
export const publicationReceipt = {
  channel_id: revisionChannel.channel_id,
  version: 8,
  profile_revision: 2,
  profile_digest: newDigest,
  baseline_complete: true,
};
export const revisionRequest: RevisionRequest = {
  expected_version: revisionChannel.version,
  profile: {
    ...channelProfile,
    context: { ...channelProfile.context, system_prompt: 'Revised instructions' },
  },
  agent_key: 'synthetic-fixture',
};
