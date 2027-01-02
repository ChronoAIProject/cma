use crate::home_recovery::{control_character, has_control_character, resume_notice_rule};
use cma_types::clock::utc_text_result;
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn numbered_lifecycle_kind(kind: MajorOpKind) -> bool {
    kind is PauseSandbox || kind is ReviveSandbox || kind is UpdateSandboxImage
}

pub open spec fn numbered_lifecycle_status(status: SandboxStatus) -> bool {
    status is Pausing || status is Reviving || status is Rotating
}

pub open spec fn numbered_lifecycle_result(
    status: SandboxStatus, held: Option<&ActiveOpLease>,
    result: Result<NumberedLifecycle<'_>, ()>,
) -> bool {
    let numbered = held matches Some(lease) && numbered_lifecycle_kind(lease.op_kind);
    let transitional = numbered_lifecycle_status(status);
    &&& ((result matches Ok(NumberedLifecycle::Required(lease))) ==> held == Some(lease))
    &&& ((result matches Ok(NumberedLifecycle::Required(_))) <==> numbered && transitional)
    &&& ((result matches Ok(NumberedLifecycle::Outside(lease))) ==> (
        (numbered ==> lease == held) && (!numbered ==> lease is None)
    ))
    &&& ((result matches Ok(NumberedLifecycle::Outside(_))) <==> !transitional)
    &&& (result is Err <==> !numbered && transitional)
}

pub open spec fn numbered_lifecycle_lease_result(lease: &LeaseObservation<'_>, valid: bool) -> bool {
    valid <==> has_non_whitespace(lease.id@) && lease.id.spec_bytes().len() <= 256
        && !has_control_character(lease.id@) && has_non_whitespace(lease.owner@)
        && 1 <= lease.origin <= lease.fence && lease.deadline_ms > 0 && lease.until_ms > 0
}

pub open spec fn numbered_lifecycle_home_result<H, R>(
    status: SandboxStatus, home: Option<(bool, Option<H>)>, recovery: Option<&R>, valid: bool,
) -> bool {
    valid <==> (home matches Some((released, Some(_))) && !released)
        && (!(status is Pausing || status is Reviving) || recovery is Some)
}

pub open spec fn lifecycle_recovery_attempt_result(
    attempted: bool, numbered: Option<&ActiveOpLease>, valid: bool,
) -> bool {
    valid <==> !attempted || (numbered matches Some(lease) && lease.op_kind is UpdateSandboxImage)
}

pub open spec fn lifecycle_update_failure_result(status: SandboxStatus, failed_at: Option<&str>, valid: bool) -> bool {
    valid <==> !(status is Rotating && failed_at is Some)
}

pub open spec fn lifecycle_home_recovery_result<P, I, U>(
    status: SandboxStatus, numbered: Option<&ActiveOpLease>, pause: Option<&P>,
    interruption: Option<&I>, unpublished: Option<&U>, attempted: bool, valid: bool,
) -> bool {
    let interrupted = numbered matches Some(lease) && (
        (lease.op_kind is ReviveSandbox && interruption is Some)
        || (lease.op_kind is UpdateSandboxImage && (unpublished is Some || attempted))
    );
    valid <==> (numbered is Some || status is Paused) && (pause is None || interrupted)
}

pub open spec fn lifecycle_retained_home_result<R, H, P, V>(
    status: SandboxStatus, runtime: Option<&R>, attachment: Option<H>, released: bool,
    receipt: Option<&P>, pool: Option<&V>, valid: bool,
) -> bool {
    let releasable = status is Retiring || status is Retired
        || (status is Failed && runtime is None && receipt is None && pool is None);
    valid <==> (runtime is None || attachment is Some)
        && (released ==> releasable) && (status is Retired ==> released)
}

pub open spec fn lifecycle_capture_stamp_result(authority: u64, completed: Option<&str>, valid: bool) -> bool {
    valid <==> authority > 0
        && (completed is None || (completed matches Some(time) && !utc_text_result(time, None)))
}

pub open spec fn lifecycle_pause_result<C, R>(
    status: SandboxStatus, notice: Option<&str>, checkpoint: Option<&C>, recovery: Option<&R>, valid: bool,
) -> bool {
    valid <==> resume_notice_rule(notice, true)
        && (notice is None || status is Pausing || status is Paused || status is Reviving || status is Rotating)
        && (status is Paused ==> checkpoint is Some || recovery is Some)
}

}
