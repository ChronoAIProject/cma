//! Validate the retained observations recorded by Sandbox runtime operations.

use super::SandboxRuntimeImageOrigin;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(verus_keep_ghost)]
include!("runtime_history_rules_spec.rs");

/// Rule — An interruption records a readable detection time and a positive memory limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures interruption_record_rule(detected, memory_limit_mib, valid)))]
pub fn interruption_record_valid(detected: Option<u64>, memory_limit_mib: u32) -> bool {
    detected.is_some() && memory_limit_mib != 0
}

/// Rule — A retained provider version has at least one byte, at most 512 bytes, and no control character.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_resource_version_rule(version, valid)))]
pub fn retained_resource_version_valid(version: &str) -> bool {
    !version.is_empty()
        && version.as_bytes().len() <= 512
        && !version.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(control: bool => ensures control == cma_sandbox_domain::home_recovery::control_character(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
        )
}

/// Rule — Either terminal timestamp settles an update request.
#[cfg_attr(verus_keep_ghost, verus_spec(terminal => ensures runtime_update_terminal_rule(completed, failed, terminal)))]
pub fn runtime_update_terminal(completed: Option<&str>, failed: Option<&str>) -> bool {
    completed.is_some() || failed.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacySettledUpdate {
    pub rollback_settled: bool,
    pub status: SandboxStatus,
    pub has_operation: bool,
    pub started: bool,
    pub has_failure: bool,
    pub has_retained_transition: bool,
}

/// Rule — The legacy rollback marker settles only a started failure on an idle Active or Paused Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures legacy_settled_update_rule(facts, settled)))]
pub fn legacy_settled_update(facts: LegacySettledUpdate) -> bool {
    facts.rollback_settled
        && matches!(facts.status, SandboxStatus::Active | SandboxStatus::Paused)
        && !facts.has_operation
        && facts.started
        && facts.has_failure
        && !facts.has_retained_transition
}

/// Rule — Failed allocation evidence must name an originating Revive fence still in execution.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures failed_revive_candidate_rule(kind, phase, originating_fence, candidate)))]
pub fn failed_revive_candidate(
    kind: MajorOpKind,
    phase: OpExecPhase,
    originating_fence: u64,
) -> bool {
    matches!(kind, MajorOpKind::ReviveSandbox)
        && matches!(phase, OpExecPhase::Executing)
        && originating_fence != 0
}

/// Rule — The original deadline equals the interruption time plus the operation budget in signed milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures failed_revive_deadline_rule(detected_seconds, budget_ms, deadline_ms, matches)))]
pub fn failed_revive_deadline_matches(
    detected_seconds: Option<u64>,
    budget_ms: u128,
    deadline_ms: i64,
) -> bool {
    let Some(seconds) = detected_seconds else {
        return false;
    };
    if seconds > (i64::MAX / 1_000) as u64 || budget_ms > i64::MAX as u128 {
        return false;
    }
    let detected_ms = seconds as i64 * 1_000;
    matches!(detected_ms.checked_add(budget_ms as i64), Some(value) if value == deadline_ms)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RecordedImageOrigin<'a> {
    pub trigger: bool,
    pub lifecycle: bool,
    pub explicit: Option<SandboxRuntimeImageOrigin>,
    pub profile_image: Option<&'a str>,
    pub machine_image: Option<&'a str>,
    pub has_custom_runtime: bool,
}

/// Rule — Only an explicitly recorded managed origin counts as a managed desktop image.
#[cfg_attr(verus_keep_ghost, verus_spec(managed => ensures explicitly_managed_image_rule(origin, managed)))]
pub fn explicitly_managed_image(origin: Option<SandboxRuntimeImageOrigin>) -> bool {
    matches!(
        origin,
        Some(SandboxRuntimeImageOrigin::ManagedDesktop | SandboxRuntimeImageOrigin::ManagedMachine)
    )
}

/// Rule — A trigger can supply its original nonempty machine image only without a profile or custom image.
#[cfg_attr(verus_keep_ghost, verus_spec(image => ensures recorded_trigger_machine_image_rule(origin, image)))]
pub fn recorded_trigger_machine_image(origin: RecordedImageOrigin<'_>) -> Option<&str> {
    if !origin.trigger
        || !matches!(
            origin.explicit,
            Some(SandboxRuntimeImageOrigin::ManagedMachine)
        )
        || origin.profile_image.is_some()
        || origin.has_custom_runtime
    {
        return None;
    }
    match origin.machine_image {
        Some(image) if !image.is_empty() => Some(image),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageOriginRefusal {
    TriggerMachineImage,
    RuntimeImageOrigin,
}

/// Rule — A recorded trigger image is qualified first. An ordinary explicit origin needs a lifecycle profile and compatible custom state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_image_origin_rule(origin, result)))]
pub fn validate_recorded_image_origin(
    origin: RecordedImageOrigin<'_>,
) -> Result<(), ImageOriginRefusal> {
    if origin.machine_image.is_some() {
        return if recorded_trigger_machine_image(origin).is_some() {
            Ok(())
        } else {
            Err(ImageOriginRefusal::TriggerMachineImage)
        };
    }
    if origin.explicit.is_some() {
        if !origin.lifecycle
            || !matches!(origin.profile_image, Some(image) if !image.is_empty())
            || (explicitly_managed_image(origin.explicit) && origin.has_custom_runtime)
        {
            return Err(ImageOriginRefusal::RuntimeImageOrigin);
        }
    }
    Ok(())
}

/// Rule — The saved observed version needs a successful clock parse before it can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_update_header_rule(checked, version, valid)))]
pub fn runtime_update_header<'a>(checked: Option<u64>, version: &'a str) -> Option<&'a str> {
    if checked.is_some() {
        Some(version)
    } else {
        None
    }
}

/// Rule — A human-readable runtime version is nonblank, bounded and free of controls.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_update_version_rule(version, valid)))]
pub fn runtime_update_version_valid(version: &str) -> bool {
    cma_sandbox_domain::home_recovery::resume_notice_valid(Some(version))
}

/// Rule — Any present update timestamp must parse. An absent optional timestamp is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures optional_update_time_rule(parsed, valid)))]
pub fn optional_update_time_valid(parsed: Option<Option<u64>>) -> bool {
    !matches!(parsed, Some(None))
}

/// Rule — Completion needs a started request without failure. Failure needs a started request and its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_update_end_rule(started, completed, failed, has_failure, valid)))]
pub fn runtime_update_end_valid(
    started: bool,
    completed: bool,
    failed: bool,
    has_failure: bool,
) -> bool {
    if completed {
        started && !has_failure && !failed
    } else if failed {
        started && has_failure
    } else {
        true
    }
}

/// Rule — The retained generation is bounded by the original high-water mark.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures suspended_runtime_generation_rule(generation, high_water, valid)))]
pub fn suspended_runtime_generation(generation: Option<u64>, high_water: u64) -> bool {
    matches!(generation, Some(value) if value > 0 && value <= high_water)
}

/// Rule — Only a paused, recovering, failed or retiring Sandbox can hold a suspended runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures suspended_runtime_status_rule(status, valid)))]
pub fn suspended_runtime_status(status: SandboxStatus) -> bool {
    matches!(
        status,
        SandboxStatus::Paused
            | SandboxStatus::Reviving
            | SandboxStatus::Rotating
            | SandboxStatus::Failed
            | SandboxStatus::Retiring
    )
}

/// Rule — No suspended record leaves nothing to validate. A retained one conflicts with an active runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspended_runtime_choice_rule(suspended, has_runtime, result)))]
pub fn suspended_runtime_choice<T>(
    suspended: Option<T>,
    has_runtime: bool,
) -> Result<Option<T>, ()> {
    match suspended {
        Some(_) if has_runtime => Err(()),
        _ => Ok(suspended),
    }
}

/// Rule — A suspended binding carries authority only with an unreleased attached Home.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures suspended_runtime_home_rule(home, valid)))]
pub fn suspended_runtime_home(home: Option<(bool, bool)>) -> bool {
    matches!(home, Some((false, true)))
}

/// Rule — Without a saved request there is no unsettled update; the terminal stamps and legacy marker are the remaining routes.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures runtime_update_settled_rule(observed, settled)))]
pub fn runtime_update_settled(observed: Option<(bool, bool)>) -> bool {
    match observed {
        None => true,
        Some((terminal, legacy)) => terminal || legacy,
    }
}

/// Rule — Only an unsettled request is returned as open.
#[cfg_attr(verus_keep_ghost, verus_spec(request =>
    requires !settled ==> open_runtime_update_has_one_answer(read),
    ensures open_runtime_update_rule(settled, read, request),
))]
pub fn open_runtime_update<T>(settled: bool, read: impl FnOnce() -> Option<T>) -> Option<T> {
    if settled {
        None
    } else {
        read()
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedTransitionHeader<'a> {
    pub sandbox: &'a str,
    pub original_sandbox: &'a str,
    pub owner: &'a str,
    pub original_owner: &'a str,
    pub expected_revision: u64,
    pub revision: u64,
    pub automatic: bool,
    pub started: bool,
    pub update_target: &'a str,
    pub request_target: &'a str,
    pub successor: u64,
    pub predecessor: u64,
    pub high_water: u64,
}

/// Rule — A retained transition preserves the exact owner, original manual request and reserved generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_transition_header_rule(header, valid)))]
pub fn retained_transition_header(header: RetainedTransitionHeader<'_>) -> bool {
    header.sandbox == header.original_sandbox
        && header.owner == header.original_owner
        && header.expected_revision < header.revision
        && !header.automatic
        && header.started
        && header.update_target == header.request_target
        && header.successor > header.predecessor
        && header.successor <= header.high_water
}

/// Rule — Only an unfinished Revive must recheck the live transition lease.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures retained_transition_recheck_rule(status, completed, required)))]
pub fn retained_transition_recheck(status: SandboxStatus, completed: bool) -> bool {
    matches!(status, SandboxStatus::Reviving) && !completed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedTransitionCustody {
    Refuse,
    Complete,
    CheckSuspended,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedTransitionLease<'a> {
    pub operation: &'a str,
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
}

/// Rule — An unfinished Revive requires exact live custody and checks the predecessor only while it remains suspended in execution.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retained_transition_custody_rule(lease, operation, followup, target, successor, high_water, suspended, next)))]
pub fn retained_transition_custody(
    lease: Option<RetainedTransitionLease<'_>>,
    operation: &str,
    followup: Option<&str>,
    target: &str,
    successor: u64,
    high_water: u64,
    suspended: bool,
) -> RetainedTransitionCustody {
    let Some(lease) = lease else {
        return RetainedTransitionCustody::Refuse;
    };
    if lease.operation != operation
        || !matches!(lease.kind, MajorOpKind::ReviveSandbox)
        || !matches!(followup, Some(image) if image == target)
        || successor != high_water
    {
        return RetainedTransitionCustody::Refuse;
    }
    if matches!(lease.phase, OpExecPhase::Executing) && suspended {
        RetainedTransitionCustody::CheckSuspended
    } else {
        RetainedTransitionCustody::Complete
    }
}

/// Rule — The retained source must request a numbered policy, a valid grant and the exact recorded native UID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_source_identity_rule(policy, grant_valid, uid, original_uid, valid)))]
pub fn retained_source_identity(
    policy: u64,
    grant_valid: bool,
    uid: Option<&str>,
    original_uid: &str,
) -> bool {
    policy != 0 && grant_valid && matches!(uid, Some(actual) if actual == original_uid)
}

/// Rule — The predecessor keeps its exact Home, runtime generation and image.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_source_binding_rule(home, expected_home, generation, expected_generation, image, expected_image, valid)))]
pub fn retained_source_binding(
    home: &str,
    expected_home: &str,
    generation: Option<u64>,
    expected_generation: u64,
    image: &str,
    expected_image: &str,
) -> bool {
    home == expected_home
        && matches!(generation, Some(value) if value == expected_generation)
        && image == expected_image
}

/// Rule — A retained transition changes its exact image or its journal recovery policy.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures retained_source_change_rule(old_image, image, old_journal, journal, changed)))]
pub fn retained_source_change(
    old_image: &str,
    image: &str,
    old_journal: bool,
    journal: bool,
) -> bool {
    old_image != image || old_journal != journal
}

/// Rule — A failed provision must preserve the retired source below the exact high-water reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures failed_provision_generations_rule(reserved, high_water, source, home_source, valid)))]
pub fn failed_provision_generations(
    reserved: u64,
    high_water: u64,
    source: Option<u64>,
    home_source: u64,
) -> bool {
    reserved == high_water
        && matches!(source, Some(value) if value == home_source)
        && home_source < reserved
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedProvisionRecord<'a> {
    pub status: SandboxStatus,
    pub owner: &'a str,
    pub original_owner: &'a str,
    pub failure_class: Option<&'a str>,
    pub has_runtime: bool,
    pub has_work_lease: bool,
    pub has_provision: bool,
    pub has_home_recovery: bool,
    pub same_source: bool,
    pub home_unreleased: Option<bool>,
    pub has_unpublished_recovery: bool,
    pub attempted_unpublished_recovery: bool,
}

/// Rule — Only a retained failed allocation with no live or competing recovery authority can carry the record.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures failed_provision_record_rule(record, valid)))]
pub fn failed_provision_record(record: FailedProvisionRecord<'_>) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("provisioning_failed"); }
    matches!(record.status, SandboxStatus::Failed)
        && record.owner == record.original_owner
        && matches!(record.failure_class, Some(class) if class == "provisioning_failed")
        && !record.has_runtime
        && !record.has_work_lease
        && !record.has_provision
        && !record.has_home_recovery
        && record.same_source
        && matches!(record.home_unreleased, Some(true))
        && !record.has_unpublished_recovery
        && !record.attempted_unpublished_recovery
}
