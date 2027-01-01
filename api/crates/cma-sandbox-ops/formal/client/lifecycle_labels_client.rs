use cma_sandbox_ops::lifecycle_failure::{CauseClass, DetailCode, Origin, Phase};

use vstd::prelude::*;

verus! {

pub fn check_lifecycle_phase_label_rule() {
    let label = Phase::Discovery.as_str();
    assert(label@ == "discovery"@); // checks lifecycle_phase_label_rule with lifecycle_labels_client::check_lifecycle_phase_label_rule in lifecycle_labels::phase_retains_all_original_labels
    let label = Phase::Execution.as_str();
    assert(label@ == "execution"@);
    let label = Phase::Reconciliation.as_str();
    assert(label@ == "reconciliation"@);
}

pub fn check_lifecycle_origin_label_rule() {
    let label = Origin::Discovery.as_str();
    assert(label@ == "discovery"@); // checks lifecycle_origin_label_rule with lifecycle_labels_client::check_lifecycle_origin_label_rule in lifecycle_labels::origin_retains_all_original_labels
    let label = Origin::OwnershipAcquire.as_str();
    assert(label@ == "ownership_acquire"@);
    let label = Origin::AuthorityScope.as_str();
    assert(label@ == "authority_scope"@);
    let label = Origin::Claim.as_str();
    assert(label@ == "claim"@);
    let label = Origin::Execute.as_str();
    assert(label@ == "execute"@);
    let label = Origin::PostWorkRead.as_str();
    assert(label@ == "post_work_read"@);
    let label = Origin::ContinuationRead.as_str();
    assert(label@ == "continuation_read"@);
    let label = Origin::Handoff.as_str();
    assert(label@ == "handoff"@);
    let label = Origin::Reconciliation.as_str();
    assert(label@ == "reconciliation"@);
    let label = Origin::Unspecified.as_str();
    assert(label@ == "unspecified"@);
}

pub fn check_lifecycle_cause_class_label_rule() {
    let label = CauseClass::OwnershipStale.as_str();
    assert(label@ == "ownership_stale"@); // checks lifecycle_cause_class_label_rule with lifecycle_labels_client::check_lifecycle_cause_class_label_rule in lifecycle_labels::cause_class_retains_all_original_labels
    let label = CauseClass::OwnershipUnavailable.as_str();
    assert(label@ == "ownership_unavailable"@);
    let label = CauseClass::OwnershipInvalid.as_str();
    assert(label@ == "ownership_invalid"@);
    let label = CauseClass::IncompatibleProtocol.as_str();
    assert(label@ == "incompatible_protocol"@);
    let label = CauseClass::StoreConflict.as_str();
    assert(label@ == "store_conflict"@);
    let label = CauseClass::StoreUnavailable.as_str();
    assert(label@ == "store_unavailable"@);
    let label = CauseClass::StoredDataInvalid.as_str();
    assert(label@ == "stored_data_invalid"@);
    let label = CauseClass::DomainRefusal.as_str();
    assert(label@ == "domain_refusal"@);
    let label = CauseClass::TaskCancelled.as_str();
    assert(label@ == "task_cancelled"@);
    let label = CauseClass::TaskPanicked.as_str();
    assert(label@ == "task_panicked"@);
}

pub fn check_lifecycle_detail_code_label_rule() {
    let label = DetailCode::NotApplicable.as_str();
    assert(label@ == "not_applicable"@); // checks lifecycle_detail_code_label_rule with lifecycle_labels_client::check_lifecycle_detail_code_label_rule in lifecycle_labels::detail_code_retains_all_original_labels
    let label = DetailCode::Suppressed.as_str();
    assert(label@ == "unstructured_detail_suppressed"@);
    let label = DetailCode::DiscoveryDeadline.as_str();
    assert(label@ == "discovery_deadline"@);
    let label = DetailCode::OwnedAgentDiscoveryDeadline.as_str();
    assert(label@ == "owned_agent_discovery_deadline"@);
    let label = DetailCode::OwnershipDeadline.as_str();
    assert(label@ == "ownership_deadline"@);
    let label = DetailCode::ReceiverRevocationUnconfirmed.as_str();
    assert(label@ == "receiver_revocation_unconfirmed"@);
    let label = DetailCode::ClaimRetryExhausted.as_str();
    assert(label@ == "claim_retry_exhausted"@);
    let label = DetailCode::ClaimReadFailed.as_str();
    assert(label@ == "claim_read_failed"@);
    let label = DetailCode::WorkspaceWaitParentFenceExhausted.as_str();
    assert(label@ == "workspace_wait_parent_fence_exhausted"@);
    let label = DetailCode::ClaimDriverFailed.as_str();
    assert(label@ == "claim_driver_failed"@);
    let label = DetailCode::ClaimPublicationCustodyFailed.as_str();
    assert(label@ == "claim_publication_custody_failed"@);
    let label = DetailCode::StartupWriteConflict.as_str();
    assert(label@ == "startup_mongo_write_conflict"@);
    let label = DetailCode::StartupTransientAbort.as_str();
    assert(label@ == "startup_mongo_transient_abort"@);
    let label = DetailCode::StartupUnknownCommit.as_str();
    assert(label@ == "startup_mongo_unknown_commit"@);
    let label = DetailCode::StartupDeadline.as_str();
    assert(label@ == "startup_store_deadline"@);
}

}
