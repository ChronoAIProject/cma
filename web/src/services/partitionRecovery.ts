import {
  PartitionInspectionSchema,
  PartitionResetRequestSchema,
  PartitionResetResponseSchema,
  type PartitionResetRequest,
} from '../api-client/cmaeg/types/channel-results';
import { clearChannelRecord, readChannelRecord } from '../state/channels';
import { segment, ServiceError, serviceRequest } from './client';
import { channelNodes, consumerConfig, object } from './channelTopology';
import type { Channel } from './channelTypes';

const unavailable = 'partition_agent_unavailable';
const missing = 'partition_agent_missing';
const providerUnavailable = 'provider_unavailable';

export function partitionRefusal(code?: string | null) {
  switch (code) {
    case unavailable:
      return 'The Agent mapped to this partition cannot accept input. The channel owner can inspect the mapping to check its status.';
    case missing:
      return 'The Agent mapped to this partition could not be found. The channel owner can inspect the mapping for a retained deletion record.';
    case providerUnavailable:
      return 'The provider could not be reached. Check channel activity before sending again.';
    default:
      return undefined;
  }
}

export function canInspectRefusal(code?: string | null) {
  return code === unavailable || code === missing;
}

const consumerIdPattern = /^(default|csm_[a-f0-9]{12})$/;
export function recoveryConsumers(channel: Channel) {
  return channelNodes(channel).consumers.flatMap((node) => {
    if (
      node.selection.kind !== 'consumer' ||
      !consumerIdPattern.test(node.selection.id) ||
      node.pending ||
      node.subtitle !== 'cma_codex'
    )
      return [];
    const config = consumerConfig(channel, node.selection.id);
    const borrowed = object(object(config.provider).target).type === 'existing_agent';
    const affinity = object(object(config.profile).environment).session_affinity;
    if (!borrowed && affinity === 'source_user') return [];
    return [{ id: node.selection.id, label: node.title, borrowed }];
  });
}

const byteLength = (value: string) => new TextEncoder().encode(value).length;
export const validPartitionKey = (value: string) => value.length > 0 && byteLength(value) <= 8192;
export const validAgentId = (value: string) => value.length > 0 && byteLength(value) <= 128;

export async function inspectPartition(
  channel: string,
  partitionKey: string,
  consumer: string,
  signal?: AbortSignal,
) {
  const query = new URLSearchParams({ partition_key: partitionKey, consumer_id: consumer });
  const value = PartitionInspectionSchema(
    await serviceRequest<unknown>(
      'event-gateway',
      `/v1/channels/${segment(channel)}/partition?${query}`,
      { signal: signal && AbortSignal.any([signal, AbortSignal.timeout(15_000)]) },
    ),
  );
  if (
    value.consumer_id !== consumer ||
    !value.transport_conversation_id ||
    !validAgentId(value.mapping.agent_id)
  )
    throw new Error('Unexpected partition inspection');
  return value;
}

interface ResetIntent {
  readonly key: string;
  readonly request: PartitionResetRequest;
  readonly conversation: string;
}

export function readResetIntent(storageKey: string): ResetIntent | undefined {
  const raw = readChannelRecord(storageKey);
  if (raw === null) return undefined;
  const { key, request, conversation } = JSON.parse(raw) as Record<string, unknown>;
  const body = PartitionResetRequestSchema(request);
  if (
    typeof key !== 'string' ||
    !/^[!-~]{1,128}$/.test(key) ||
    typeof conversation !== 'string' ||
    !conversation ||
    !validPartitionKey(body.partition_key) ||
    !validAgentId(body.expected_agent_id) ||
    (body.consumer_id != null && !consumerIdPattern.test(body.consumer_id))
  )
    throw new Error('Invalid retained partition reset request');
  return { key, request: body, conversation };
}

export function clearResetIntent(storageKey: string, key: string) {
  if (readResetIntent(storageKey)?.key === key) clearChannelRecord(storageKey);
}

export async function resetPartition(channel: string, intent: ResetIntent) {
  const receipt = PartitionResetResponseSchema(
    await serviceRequest<unknown>(
      'event-gateway',
      `/v1/channels/${segment(channel)}/partition/resets`,
      {
        method: 'POST',
        headers: { 'Idempotency-Key': intent.key },
        body: JSON.stringify(intent.request),
      },
    ),
  );
  if (
    receipt.consumer_id !== (intent.request.consumer_id ?? 'default') ||
    receipt.transport_conversation_id !== intent.conversation ||
    receipt.reset.previous_agent_id !== intent.request.expected_agent_id ||
    !validAgentId(receipt.reset.successor_agent_id) ||
    receipt.reset.successor_agent_id === receipt.reset.previous_agent_id
  )
    throw new Error('Unexpected partition reset receipt');
}

const resetRefusals = new Map([
  [
    'partition_reset_disabled',
    'Partition reset is currently disabled. Contact the service operator.',
  ],
  [
    'partition_reset_existing_agent',
    'This consumer uses an existing Agent. Manage that Agent or update the consumer configuration.',
  ],
  [
    'partition_reset_affinity_unsupported',
    'This consumer does not use a supported conversation partition.',
  ],
  [
    'partition_reset_binding_not_ready',
    'The consumer binding is not ready. Check its configuration before inspecting again.',
  ],
  [
    'partition_reset_mapping_retired',
    'This mapping has been retired. Inspect the current partition.',
  ],
  [
    'partition_reset_agent_missing',
    'There is no retained deletion record for the mapped Agent. Contact the service operator.',
  ],
  [
    'partition_reset_agent_not_deleted',
    'The mapped Agent is not terminally deleted. Check its lifecycle status.',
  ],
  [
    'partition_reset_cleanup_pending',
    'Deletion cleanup is still in progress. Inspect again after cleanup finishes.',
  ],
  [
    'partition_reset_parents_unavailable',
    'The parent Sandbox or Workspace is unavailable. Check those resources before trying again.',
  ],
  [
    'partition_reset_mapping_missing',
    'No mapping was found. Check the partition key and consumer.',
  ],
  ['partition_reset_mapping_changed', 'The mapped Agent changed. Inspect the partition again.'],
  [
    'partition_reset_destination_exists',
    'A successor mapping already exists. Inspect the current partition.',
  ],
  [
    'partition_reset_capacity',
    'This binding reached its reset limit. Contact the service operator.',
  ],
  [
    'partition_reset_unsupported',
    'Partition reset is unavailable with the current storage configuration.',
  ],
]);

export function resetRefusalMessage(reason?: string | null) {
  return reason ? resetRefusals.get(reason) : undefined;
}

export function resetRefusal(error: unknown) {
  if (!(error instanceof ServiceError) || error.status !== 409 || error.code !== 'conflict')
    return undefined;
  return resetRefusalMessage(error.message);
}
