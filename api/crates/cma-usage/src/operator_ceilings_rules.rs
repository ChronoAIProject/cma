//! Persistence decisions for the independent operator ceilings singleton.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("operator_ceilings_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CeilingsField<T> {
    Default,
    Decode(T),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures operator_ceilings_field_rule(field, plan)))]
pub fn operator_ceilings_field<T>(field: Option<Result<T, ()>>) -> CeilingsField<T> {
    match field {
        None => CeilingsField::Default,
        Some(Ok(document)) => CeilingsField::Decode(document),
        Some(Err(())) => CeilingsField::Malformed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CeilingsFence {
    Insert,
    SetInitial,
    SetRevision(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CeilingsWrite<T> {
    Unchanged,
    Update { next: T, fence: CeilingsFence },
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures operator_ceilings_write_rule(next, document_present, revision, write)))]
pub fn operator_ceilings_write<T>(
    next: Option<T>,
    document_present: bool,
    revision: u64,
) -> CeilingsWrite<T> {
    let Some(next) = next else {
        return CeilingsWrite::Unchanged;
    };
    let fence = if !document_present {
        CeilingsFence::Insert
    } else if revision == 0 {
        CeilingsFence::SetInitial
    } else {
        CeilingsFence::SetRevision(revision)
    };
    CeilingsWrite::Update { next, fence }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_ceilings_evidence_rule(evidence, result)))]
pub fn operator_ceilings_evidence<T>(evidence: Option<T>) -> Result<T, ()> {
    match evidence {
        Some(evidence) => Ok(evidence),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CeilingsFailure<Driver, Domain> {
    Driver { error: Driver, retry: bool },
    Domain(Domain),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CeilingsFailureAction<Driver, Domain> {
    Retry,
    Driver(Driver),
    Domain(Domain),
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures operator_ceilings_failure_rule(failure, action)))]
pub fn operator_ceilings_failure<Driver, Domain>(
    failure: CeilingsFailure<Driver, Domain>,
) -> CeilingsFailureAction<Driver, Domain> {
    match failure {
        CeilingsFailure::Driver { retry: true, .. } => CeilingsFailureAction::Retry,
        CeilingsFailure::Driver { error, retry: false } => CeilingsFailureAction::Driver(error),
        CeilingsFailure::Domain(error) => CeilingsFailureAction::Domain(error),
    }
}
