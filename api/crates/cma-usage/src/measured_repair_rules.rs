//! Admission and custody decisions for retained measured repair.
use crate::{
    completeness_contract::digest,
    measured_prepare_rules::{measured_bridge_resource_match, MeasuredPrepareResource},
    measured_record_rules::measured_id,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_repair_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredRepairSource<'a> {
    pub stream: &'a str,
    pub epoch: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub namespace: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredRepairManifest<'a> {
    pub version: u8,
    pub hold: Option<&'a str>,
    pub minute: u64,
    pub source: &'a str,
    pub scope: MeasuredRepairSource<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_repair_scope_rule(manifest, current, requested_source, requested_minute, accepted)
))]
pub fn measured_repair_scope(
    manifest: &MeasuredRepairManifest<'_>,
    current: &MeasuredRepairSource<'_>,
    requested_source: &str,
    requested_minute: u64,
) -> bool {
    manifest.version == 1
        && manifest.hold.is_none()
        && manifest.minute == requested_minute
        && manifest.scope.stream == current.stream
        && manifest.source == requested_source
        && manifest.scope.epoch == current.epoch
        && manifest.scope.owner == current.owner
        && manifest.scope.issuer == current.issuer
        && manifest.scope.namespace == current.namespace
        && manifest.scope.sandbox == current.sandbox
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_repair_predecessor_rule(head_event, expected_event, head_resource, original_resource, accepted)
))]
pub fn measured_repair_predecessor(
    head_event: &str,
    expected_event: &str,
    head_resource: MeasuredPrepareResource<'_>,
    original_resource: MeasuredPrepareResource<'_>,
) -> bool {
    head_event == expected_event
        && measured_bridge_resource_match(head_resource, original_resource, false)
        && measured_bridge_resource_match(head_resource, original_resource, true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredRepairRequestPlan {
    Complete,
    Preview,
    Apply,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_repair_request_plan_rule(completed, apply, plan)
))]
pub fn measured_repair_request_plan(completed: bool, apply: bool) -> MeasuredRepairRequestPlan {
    if completed {
        MeasuredRepairRequestPlan::Complete
    } else if apply {
        MeasuredRepairRequestPlan::Apply
    } else {
        MeasuredRepairRequestPlan::Preview
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_repair_finish_rule(work, release, result)
))]
pub fn measured_repair_finish<E>(work: Result<bool, E>, release: Result<(), E>) -> Result<bool, E> {
    let done = work?;
    release?;
    Ok(done)
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures measured_repair_admission_rule(source, predecessor, evidence, minute, admitted)
))]
pub fn measured_repair_admission(
    source: &str,
    predecessor: &str,
    evidence: &str,
    minute: u64,
) -> bool {
    measured_id(source)
        && measured_id(predecessor)
        && digest(evidence)
        && minute.is_multiple_of(60)
        && minute <= i64::MAX as u64 / 1000 - 60
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredRepairAttempt {
    Corrupt,
    Complete,
    ReadHold,
    Pending,
    Publish,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_repair_attempt_rule(complete, hold, plan)
))]
pub fn measured_repair_attempt(
    complete: Option<bool>,
    hold: Option<bool>,
) -> MeasuredRepairAttempt {
    match complete {
        None => MeasuredRepairAttempt::Corrupt,
        Some(true) => MeasuredRepairAttempt::Complete,
        Some(false) => match hold {
            None => MeasuredRepairAttempt::ReadHold,
            Some(true) => MeasuredRepairAttempt::Pending,
            Some(false) => MeasuredRepairAttempt::Publish,
        },
    }
}
