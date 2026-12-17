//! Collections whose stores activate separately from the base runtime grant.
// These stores activate separately. Existing credentials still start while disabled.
pub(crate) const OPTIONAL_COLLECTIONS: &[&str] = &[
    super::super::migrations::usage_projections::COLLECTION,
    super::super::retained_consents::COLLECTION,
    super::super::migrations::measured_custody::COLLECTION,
    super::super::migrations::measured_batches::COLLECTION,
    super::super::migrations::measured_index::PROJECTIONS,
    super::super::migrations::measured_index::MANIFESTS,
    super::super::migrations::measured_index::BATCHES,
    super::super::agent_log_segments::active_proof::COLLECTION,
    crate::store::legacy_answer::COLLECTION,
    super::super::sandbox_usage_export::CAPTURES,
    super::super::sandbox_usage_export::EVIDENCE,
    super::super::sandbox_usage_export::OUTBOX,
    super::super::sandbox_usage_export::STREAMS,
    super::super::sandbox_usage_export::INVENTORY,
    super::super::home_backups::SCHEDULES_COLLECTION,
    super::super::home_backups::BACKUPS_COLLECTION,
    super::super::allocation_buckets::COLLECTION,
    super::super::agent_observation::COLLECTION,
    super::super::released_runtimes::COLLECTION,
    super::super::released_runtimes::TRANSITIONS_COLLECTION,
    super::super::legacy_schema::NATIVE_COLD_POOL_RETIREMENTS,
    super::super::creation_outcomes::COLLECTION,
    cma_service_migrations::warm_pool_v2::LANE_RELEASES,
    cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2,
    cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES,
    // Resource execution reads its activation record on ordinary share and
    // revocation paths; credentials issued before it still start.
    "resource_execution_effects_v1",
    "resource_execution_grants_v1",
    "resource_execution_records_v1",
    "resource_revocation_operations_v1",
    // Account erasure control: used only while account deletion is enabled.
    super::super::account_deletions::PROGRESS,
    super::super::account_deletions::DRAIN_EVIDENCE,
    super::super::account_erasure::qualification_record::QUALIFICATIONS,
];
