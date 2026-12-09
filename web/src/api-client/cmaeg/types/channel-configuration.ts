import {
  array,
  boolean,
  integer,
  nullable,
  object,
  optional,
  text,
  type Output,
} from '../../schema.js';
import { AdmissionPolicySchema } from './channels.js';

// Only view states can fall back. The other fields still require their wire types.
function stateValue(fallback: string, ...known: string[]) {
  return (value: unknown): string => {
    const state = optional(text)(value);
    return state !== undefined && known.includes(state) ? state : fallback;
  };
}

const reasonCode = (value: unknown): string => optional(text)(value) ?? 'unknown';

const sourceManagement = object({
  authority: optional(text),
  can_edit: boolean,
  reason_code: reasonCode,
});

function SourceAdmissionManagementSchema(value: unknown) {
  const management = sourceManagement(value);
  const known = management.authority === 'channel' || management.authority === 'unknown';
  const authority = known ? (management.authority ?? 'unknown') : 'unknown';
  return { ...management, authority, can_edit: known && management.can_edit };
}
export type SourceAdmissionManagement = Output<typeof SourceAdmissionManagementSchema>;

const SourceConfigurationSyncSchema = object({
  status: stateValue('unknown', 'not_required'),
});
export type SourceConfigurationSync = Output<typeof SourceConfigurationSyncSchema>;

const SourceConfigurationEffectivitySchema = object({
  status: stateValue('unconfirmed'),
});
export type SourceConfigurationEffectivity = Output<typeof SourceConfigurationEffectivitySchema>;

const SourceConfigurationViewSchema = object({
  source_id: text,
  identity_scope: text,
  saved_admission: optional(nullable(AdmissionPolicySchema)),
  identity_verification: stateValue(
    'unknown',
    'platform_verified',
    'trusted_normalized',
    'unavailable',
  ),
  management: SourceAdmissionManagementSchema,
  sync: SourceConfigurationSyncSchema,
  effectivity: SourceConfigurationEffectivitySchema,
});
export type SourceConfigurationView = Output<typeof SourceConfigurationViewSchema>;

const futureAssignments = 'future_partition_assignments';
const profileRevision = object({
  consumer_id: text,
  scope: stateValue('unknown', futureAssignments),
  availability: stateValue(
    'unknown',
    'ready',
    'disabled',
    'baseline_required',
    'unsupported',
    'restricted',
  ),
  reason_code: reasonCode,
  current_revision: optional(nullable(integer)),
  profile_digest: text,
  baseline_complete: optional(nullable(boolean)),
  editable_fields: array(text),
  requires_new_agent_key: boolean,
  restrictions: array(text),
});
function ProfileRevisionConfigurationViewSchema(value: unknown) {
  const revision = profileRevision(value);
  const availability = revision.scope === futureAssignments ? revision.availability : 'unknown';
  return {
    ...revision,
    availability,
    editable_fields: availability === 'ready' ? revision.editable_fields : [],
  };
}
export type ProfileRevisionConfigurationView = Output<
  typeof ProfileRevisionConfigurationViewSchema
>;

export const ChannelConfigurationViewSchema = object({
  channel_id: text,
  record_id: text,
  channel_version: integer,
  observed_at: text,
  sources: array(SourceConfigurationViewSchema),
  profile_revision: ProfileRevisionConfigurationViewSchema,
});
export type ChannelConfigurationView = Output<typeof ChannelConfigurationViewSchema>;
