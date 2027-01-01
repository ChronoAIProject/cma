use crate::retry_rules::{ownership_detail_rule, store_detail_rule};

verus! {
pub open spec fn lifecycle_detail_flags_rule(detail: DetailCode, result: (bool, bool)) -> bool {
    result.0 == (detail != DetailCode::NotApplicable && detail != DetailCode::Suppressed)
        && result.1 == (detail == DetailCode::Suppressed)
}

pub open spec fn unavailable_detail_rule(detail: UnavailableDetail, result: DetailCode) -> bool {
    (detail is DiscoveryDeadline && result is DiscoveryDeadline)
        || (detail is OwnedAgentDiscoveryDeadline && result is OwnedAgentDiscoveryDeadline)
        || (detail is StartupWriteConflict && result is StartupWriteConflict)
        || (detail is StartupTransientAbort && result is StartupTransientAbort)
        || (detail is StartupUnknownCommit && result is StartupUnknownCommit)
        || (detail is StartupDeadline && result is StartupDeadline)
        || (detail is OwnershipDeadline && result is OwnershipDeadline)
        || (detail is ReceiverRevocationUnconfirmed && result is ReceiverRevocationUnconfirmed)
        || (detail is Suppressed && result is Suppressed)
}

pub open spec fn store_failure_fields_rule(
    origin: Origin, source: StoreFailureSource<'_>, result: (CauseClass, DetailCode),
) -> bool {
    match result.0 {
        CauseClass::StoreConflict => source is Conflict && result.1 is NotApplicable,
        CauseClass::StoreUnavailable => match source {
            StoreFailureSource::CleanupCapacity => result.1 is NotApplicable,
            StoreFailureSource::Unavailable(text) => exists|detail: UnavailableDetail|
                #[trigger] unavailable_detail_rule(detail, result.1)
                    && store_detail_rule(origin is Discovery, text, detail),
            _ => false,
        },
        CauseClass::StoredDataInvalid => source is Corrupt && result.1 is Suppressed,
        CauseClass::DomainRefusal =>
            (source is InvalidTransaction && result.1 is Suppressed)
                || (source is Other && result.1 is NotApplicable),
        _ => false,
    }
}

pub open spec fn claim_failure_fields_rule(
    source: StoreFailureSource<'_>, detail: Option<ClaimFailureSource>, prior: Option<u64>,
    result: (CauseClass, DetailCode, Option<u64>),
) -> bool {
    let custom = source is Unavailable && detail.is_some();
    if !custom {
        result.2.is_none() && store_failure_fields_rule(Origin::Claim, source, (result.0, result.1))
    } else {
        result.0 is StoreUnavailable && match result.1 {
            DetailCode::WorkspaceWaitParentFenceExhausted => match detail.unwrap() {
                ClaimFailureSource::WorkspaceWaitParentFenceExhausted { revision } =>
                    result.2 == if prior.is_none() { Some(revision) } else { None },
                _ => false,
            },
            DetailCode::ClaimRetryExhausted => detail.unwrap() is RetryExhausted && result.2.is_none(),
            DetailCode::ClaimReadFailed => detail.unwrap() is Read && result.2.is_none(),
            DetailCode::ClaimDriverFailed => detail.unwrap() is Driver && result.2.is_none(),
            DetailCode::ClaimPublicationCustodyFailed => detail.unwrap() is PublicationCustody && result.2.is_none(),
            _ => false,
        }
    }
}

pub open spec fn ownership_failure_fields_rule(
    origin: Origin, source: OwnershipFailureSource<'_>, result: (CauseClass, DetailCode),
) -> bool {
    match result.0 {
        CauseClass::OwnershipStale => source is Stale && result.1 is NotApplicable,
        CauseClass::IncompatibleProtocol => source is IncompatibleProtocol && result.1 is NotApplicable,
        CauseClass::OwnershipInvalid => source is Invalid && result.1 is Suppressed,
        CauseClass::OwnershipUnavailable => match source {
            OwnershipFailureSource::Unavailable(text) => exists|detail: UnavailableDetail|
                #[trigger] unavailable_detail_rule(detail, result.1)
                    && ownership_detail_rule(origin is OwnershipAcquire, origin is Handoff, text, detail),
            _ => false,
        },
        _ => false,
    }
}
}

verus! {

pub open spec fn lifecycle_phase_label_rule(value: Phase, result: &str) -> bool {
    let label = match value {
        Phase::Discovery => "discovery"@,
        Phase::Execution => "execution"@,
        Phase::Reconciliation => "reconciliation"@,
    };
    result@ == label
}

pub open spec fn lifecycle_origin_label_rule(value: Origin, result: &str) -> bool {
    let label = match value {
        Origin::Discovery => "discovery"@,
        Origin::OwnershipAcquire => "ownership_acquire"@,
        Origin::AuthorityScope => "authority_scope"@,
        Origin::Claim => "claim"@,
        Origin::Execute => "execute"@,
        Origin::PostWorkRead => "post_work_read"@,
        Origin::ContinuationRead => "continuation_read"@,
        Origin::Handoff => "handoff"@,
        Origin::Reconciliation => "reconciliation"@,
        Origin::Unspecified => "unspecified"@,
    };
    result@ == label
}

pub open spec fn lifecycle_cause_class_label_rule(value: CauseClass, result: &str) -> bool {
    let label = match value {
        CauseClass::OwnershipStale => "ownership_stale"@,
        CauseClass::OwnershipUnavailable => "ownership_unavailable"@,
        CauseClass::OwnershipInvalid => "ownership_invalid"@,
        CauseClass::IncompatibleProtocol => "incompatible_protocol"@,
        CauseClass::StoreConflict => "store_conflict"@,
        CauseClass::StoreUnavailable => "store_unavailable"@,
        CauseClass::StoredDataInvalid => "stored_data_invalid"@,
        CauseClass::DomainRefusal => "domain_refusal"@,
        CauseClass::TaskCancelled => "task_cancelled"@,
        CauseClass::TaskPanicked => "task_panicked"@,
    };
    result@ == label
}

pub open spec fn lifecycle_detail_code_label_rule(value: DetailCode, result: &str) -> bool {
    let label = match value {
        DetailCode::NotApplicable => "not_applicable"@,
        DetailCode::Suppressed => "unstructured_detail_suppressed"@,
        DetailCode::DiscoveryDeadline => "discovery_deadline"@,
        DetailCode::OwnedAgentDiscoveryDeadline => "owned_agent_discovery_deadline"@,
        DetailCode::OwnershipDeadline => "ownership_deadline"@,
        DetailCode::ReceiverRevocationUnconfirmed => "receiver_revocation_unconfirmed"@,
        DetailCode::ClaimRetryExhausted => "claim_retry_exhausted"@,
        DetailCode::ClaimReadFailed => "claim_read_failed"@,
        DetailCode::WorkspaceWaitParentFenceExhausted => "workspace_wait_parent_fence_exhausted"@,
        DetailCode::ClaimDriverFailed => "claim_driver_failed"@,
        DetailCode::ClaimPublicationCustodyFailed => "claim_publication_custody_failed"@,
        DetailCode::StartupWriteConflict => "startup_mongo_write_conflict"@,
        DetailCode::StartupTransientAbort => "startup_mongo_transient_abort"@,
        DetailCode::StartupUnknownCommit => "startup_mongo_unknown_commit"@,
        DetailCode::StartupDeadline => "startup_store_deadline"@,
    };
    result@ == label
}

}
