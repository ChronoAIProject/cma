use crate::store;
use store::retained_consents;

pub(crate) const OPTIONAL_COLLECTIONS: &[&str] = &[
    store::sandbox_mongo::AGENT_COMMAND_FUNDING_ATTEMPTS,
    store::migrations::usage_projections::COLLECTION,
    retained_consents::COLLECTION,
    store::migrations::measured_custody::COLLECTION,
    store::migrations::measured_batches::COLLECTION,
    store::migrations::measured_index::PROJECTIONS,
    store::migrations::measured_index::MANIFESTS,
    store::migrations::measured_index::BATCHES,
    store::agent_log_segments::active_proof::COLLECTION,
    store::legacy_answer::COLLECTION,
    store::sandbox_usage_export::CAPTURES,
    store::sandbox_usage_export::EVIDENCE,
    store::sandbox_usage_export::OUTBOX,
    store::sandbox_usage_export::STREAMS,
    store::sandbox_usage_export::INVENTORY,
    store::home_backups::SCHEDULES_COLLECTION,
    store::home_backups::BACKUPS_COLLECTION,
    store::allocation_buckets::COLLECTION,
    store::agent_observation::COLLECTION,
    store::released_runtimes::COLLECTION,
    store::released_runtimes::TRANSITIONS_COLLECTION,
    store::native_cold_pool_retirements::COLLECTION,
    store::creation_outcomes::COLLECTION,
    // Resource execution reads its activation record on ordinary share and
    // revocation paths; credentials issued before it still start.
    "resource_execution_effects_v1",
    "resource_execution_grants_v1",
    "resource_execution_records_v1",
    "resource_revocation_operations_v1",
];
