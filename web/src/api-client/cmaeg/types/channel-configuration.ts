import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  object,
  optional,
  text,
  type Output,
} from '../../schema.js';
import { AdmissionPolicySchema } from './channels.js';

const ConfigurationReasonCodeSchema = enumeration(
  'channel_admission',
  'upstream_authority_unconfirmed',
  'admission_not_applicable',
  'channel_creation_incomplete',
  'channel_mutation_pending',
  'profile_revision_writes_disabled',
  'profile_revision_unsupported',
  'profile_revision_custody_unavailable',
  'profile_revision_baseline_required',
  'profile_revision_capacity_reached',
  'profile_revision_ready',
);
export type ConfigurationReasonCode = Output<typeof ConfigurationReasonCodeSchema>;

const SourceIdentityVerificationSchema = enumeration(
  'platform_verified',
  'trusted_normalized',
  'unavailable',
);
export type SourceIdentityVerification = Output<typeof SourceIdentityVerificationSchema>;

const SourceAdmissionAuthoritySchema = enumeration('channel', 'unknown');
export type SourceAdmissionAuthority = Output<typeof SourceAdmissionAuthoritySchema>;

const SourceAdmissionManagementSchema = object({
  authority: SourceAdmissionAuthoritySchema,
  can_edit: boolean,
  reason_code: ConfigurationReasonCodeSchema,
});
export type SourceAdmissionManagement = Output<typeof SourceAdmissionManagementSchema>;

const SourceConfigurationSyncStatusSchema = enumeration('not_required', 'unknown');
export type SourceConfigurationSyncStatus = Output<typeof SourceConfigurationSyncStatusSchema>;

const SourceConfigurationSyncSchema = object({ status: SourceConfigurationSyncStatusSchema });
export type SourceConfigurationSync = Output<typeof SourceConfigurationSyncSchema>;

const SourceConfigurationEffectivityStatusSchema = enumeration('unconfirmed');
export type SourceConfigurationEffectivityStatus = Output<
  typeof SourceConfigurationEffectivityStatusSchema
>;

const SourceConfigurationEffectivitySchema = object({
  status: SourceConfigurationEffectivityStatusSchema,
});
export type SourceConfigurationEffectivity = Output<typeof SourceConfigurationEffectivitySchema>;

const SourceConfigurationViewSchema = object({
  source_id: text,
  identity_scope: text,
  saved_admission: optional(nullable(AdmissionPolicySchema)),
  identity_verification: SourceIdentityVerificationSchema,
  management: SourceAdmissionManagementSchema,
  sync: SourceConfigurationSyncSchema,
  effectivity: SourceConfigurationEffectivitySchema,
});
export type SourceConfigurationView = Output<typeof SourceConfigurationViewSchema>;

const ProfileRevisionScopeSchema = enumeration('future_partition_assignments');
export type ProfileRevisionScope = Output<typeof ProfileRevisionScopeSchema>;

const ProfileRevisionAvailabilitySchema = enumeration(
  'ready',
  'disabled',
  'baseline_required',
  'unsupported',
  'restricted',
  'unknown',
);
export type ProfileRevisionAvailability = Output<typeof ProfileRevisionAvailabilitySchema>;

const ProfileRevisionConfigurationViewSchema = object({
  consumer_id: text,
  scope: ProfileRevisionScopeSchema,
  availability: ProfileRevisionAvailabilitySchema,
  reason_code: ConfigurationReasonCodeSchema,
  current_revision: optional(nullable(integer)),
  profile_digest: text,
  baseline_complete: optional(nullable(boolean)),
  editable_fields: array(text),
  requires_new_agent_key: boolean,
  restrictions: array(ConfigurationReasonCodeSchema),
});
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
