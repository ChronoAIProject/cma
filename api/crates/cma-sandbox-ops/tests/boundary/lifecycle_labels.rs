use cma_sandbox_ops::lifecycle_failure::{CauseClass, DetailCode, Origin, Phase};

#[test]
fn phase_retains_all_original_labels() {
    assert_eq!(Phase::Discovery.as_str(), "discovery");
    assert_eq!(serde_json::to_value(Phase::Discovery).unwrap(), "discovery");
    assert_eq!(Phase::Execution.as_str(), "execution");
    assert_eq!(serde_json::to_value(Phase::Execution).unwrap(), "execution");
    assert_eq!(Phase::Reconciliation.as_str(), "reconciliation");
    assert_eq!(
        serde_json::to_value(Phase::Reconciliation).unwrap(),
        "reconciliation"
    );
}

#[test]
fn origin_retains_all_original_labels() {
    assert_eq!(Origin::Discovery.as_str(), "discovery");
    assert_eq!(
        serde_json::to_value(Origin::Discovery).unwrap(),
        "discovery"
    );
    assert_eq!(Origin::OwnershipAcquire.as_str(), "ownership_acquire");
    assert_eq!(
        serde_json::to_value(Origin::OwnershipAcquire).unwrap(),
        "ownership_acquire"
    );
    assert_eq!(Origin::AuthorityScope.as_str(), "authority_scope");
    assert_eq!(
        serde_json::to_value(Origin::AuthorityScope).unwrap(),
        "authority_scope"
    );
    assert_eq!(Origin::Claim.as_str(), "claim");
    assert_eq!(serde_json::to_value(Origin::Claim).unwrap(), "claim");
    assert_eq!(Origin::Execute.as_str(), "execute");
    assert_eq!(serde_json::to_value(Origin::Execute).unwrap(), "execute");
    assert_eq!(Origin::PostWorkRead.as_str(), "post_work_read");
    assert_eq!(
        serde_json::to_value(Origin::PostWorkRead).unwrap(),
        "post_work_read"
    );
    assert_eq!(Origin::ContinuationRead.as_str(), "continuation_read");
    assert_eq!(
        serde_json::to_value(Origin::ContinuationRead).unwrap(),
        "continuation_read"
    );
    assert_eq!(Origin::Handoff.as_str(), "handoff");
    assert_eq!(serde_json::to_value(Origin::Handoff).unwrap(), "handoff");
    assert_eq!(Origin::Reconciliation.as_str(), "reconciliation");
    assert_eq!(
        serde_json::to_value(Origin::Reconciliation).unwrap(),
        "reconciliation"
    );
    assert_eq!(Origin::Unspecified.as_str(), "unspecified");
    assert_eq!(
        serde_json::to_value(Origin::Unspecified).unwrap(),
        "unspecified"
    );
}

#[test]
fn cause_class_retains_all_original_labels() {
    assert_eq!(CauseClass::OwnershipStale.as_str(), "ownership_stale");
    assert_eq!(
        serde_json::to_value(CauseClass::OwnershipStale).unwrap(),
        "ownership_stale"
    );
    assert_eq!(
        CauseClass::OwnershipUnavailable.as_str(),
        "ownership_unavailable"
    );
    assert_eq!(
        serde_json::to_value(CauseClass::OwnershipUnavailable).unwrap(),
        "ownership_unavailable"
    );
    assert_eq!(CauseClass::OwnershipInvalid.as_str(), "ownership_invalid");
    assert_eq!(
        serde_json::to_value(CauseClass::OwnershipInvalid).unwrap(),
        "ownership_invalid"
    );
    assert_eq!(
        CauseClass::IncompatibleProtocol.as_str(),
        "incompatible_protocol"
    );
    assert_eq!(
        serde_json::to_value(CauseClass::IncompatibleProtocol).unwrap(),
        "incompatible_protocol"
    );
    assert_eq!(CauseClass::StoreConflict.as_str(), "store_conflict");
    assert_eq!(
        serde_json::to_value(CauseClass::StoreConflict).unwrap(),
        "store_conflict"
    );
    assert_eq!(CauseClass::StoreUnavailable.as_str(), "store_unavailable");
    assert_eq!(
        serde_json::to_value(CauseClass::StoreUnavailable).unwrap(),
        "store_unavailable"
    );
    assert_eq!(
        CauseClass::StoredDataInvalid.as_str(),
        "stored_data_invalid"
    );
    assert_eq!(
        serde_json::to_value(CauseClass::StoredDataInvalid).unwrap(),
        "stored_data_invalid"
    );
    assert_eq!(CauseClass::DomainRefusal.as_str(), "domain_refusal");
    assert_eq!(
        serde_json::to_value(CauseClass::DomainRefusal).unwrap(),
        "domain_refusal"
    );
    assert_eq!(CauseClass::TaskCancelled.as_str(), "task_cancelled");
    assert_eq!(
        serde_json::to_value(CauseClass::TaskCancelled).unwrap(),
        "task_cancelled"
    );
    assert_eq!(CauseClass::TaskPanicked.as_str(), "task_panicked");
    assert_eq!(
        serde_json::to_value(CauseClass::TaskPanicked).unwrap(),
        "task_panicked"
    );
}

#[test]
fn detail_code_retains_all_original_labels() {
    assert_eq!(DetailCode::NotApplicable.as_str(), "not_applicable");
    assert_eq!(
        serde_json::to_value(DetailCode::NotApplicable).unwrap(),
        "not_applicable"
    );
    assert_eq!(
        DetailCode::Suppressed.as_str(),
        "unstructured_detail_suppressed"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::Suppressed).unwrap(),
        "unstructured_detail_suppressed"
    );
    assert_eq!(DetailCode::DiscoveryDeadline.as_str(), "discovery_deadline");
    assert_eq!(
        serde_json::to_value(DetailCode::DiscoveryDeadline).unwrap(),
        "discovery_deadline"
    );
    assert_eq!(
        DetailCode::OwnedAgentDiscoveryDeadline.as_str(),
        "owned_agent_discovery_deadline"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::OwnedAgentDiscoveryDeadline).unwrap(),
        "owned_agent_discovery_deadline"
    );
    assert_eq!(DetailCode::OwnershipDeadline.as_str(), "ownership_deadline");
    assert_eq!(
        serde_json::to_value(DetailCode::OwnershipDeadline).unwrap(),
        "ownership_deadline"
    );
    assert_eq!(
        DetailCode::ReceiverRevocationUnconfirmed.as_str(),
        "receiver_revocation_unconfirmed"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::ReceiverRevocationUnconfirmed).unwrap(),
        "receiver_revocation_unconfirmed"
    );
    assert_eq!(
        DetailCode::ClaimRetryExhausted.as_str(),
        "claim_retry_exhausted"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::ClaimRetryExhausted).unwrap(),
        "claim_retry_exhausted"
    );
    assert_eq!(DetailCode::ClaimReadFailed.as_str(), "claim_read_failed");
    assert_eq!(
        serde_json::to_value(DetailCode::ClaimReadFailed).unwrap(),
        "claim_read_failed"
    );
    assert_eq!(
        DetailCode::WorkspaceWaitParentFenceExhausted.as_str(),
        "workspace_wait_parent_fence_exhausted"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::WorkspaceWaitParentFenceExhausted).unwrap(),
        "workspace_wait_parent_fence_exhausted"
    );
    assert_eq!(
        DetailCode::ClaimDriverFailed.as_str(),
        "claim_driver_failed"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::ClaimDriverFailed).unwrap(),
        "claim_driver_failed"
    );
    assert_eq!(
        DetailCode::ClaimPublicationCustodyFailed.as_str(),
        "claim_publication_custody_failed"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::ClaimPublicationCustodyFailed).unwrap(),
        "claim_publication_custody_failed"
    );
    assert_eq!(
        DetailCode::StartupWriteConflict.as_str(),
        "startup_mongo_write_conflict"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::StartupWriteConflict).unwrap(),
        "startup_mongo_write_conflict"
    );
    assert_eq!(
        DetailCode::StartupTransientAbort.as_str(),
        "startup_mongo_transient_abort"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::StartupTransientAbort).unwrap(),
        "startup_mongo_transient_abort"
    );
    assert_eq!(
        DetailCode::StartupUnknownCommit.as_str(),
        "startup_mongo_unknown_commit"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::StartupUnknownCommit).unwrap(),
        "startup_mongo_unknown_commit"
    );
    assert_eq!(
        DetailCode::StartupDeadline.as_str(),
        "startup_store_deadline"
    );
    assert_eq!(
        serde_json::to_value(DetailCode::StartupDeadline).unwrap(),
        "startup_store_deadline"
    );
}
