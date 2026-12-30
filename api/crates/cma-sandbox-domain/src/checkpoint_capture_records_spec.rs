use cma_types::clock::utc_text_result;
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;
use crate::runtime_binding::exact_runtime_binding_fields;
pub use crate::store::runtime_activity::order::{equal_prefix, strict_byte_order};

verus! {

pub open spec fn checkpoint_work_fields(work: &CheckpointCaptureWork)
    -> (Seq<char>, u64, u32, Option<(Seq<char>, u64, Seq<char>)>)
{
    let lease = match &work.lease {
        Some(lease) => Some((lease.holder@, lease.fence, lease.expires_at@)),
        None => None,
    };
    (work.ready_at@, work.next_fence, work.attempts, lease)
}

pub open spec fn checkpoint_capture_fields(capture: &SandboxCheckpointCapture)
    -> (Seq<char>, Seq<char>, u64, SandboxCheckpointCapturePhase)
{
    (capture.capture_id@, capture.started_at@, capture.checkpoint_epoch, capture.phase)
}

pub open spec fn checkpoint_capture_preservation_rule(
    current: Option<&SandboxCheckpointCapture>,
    next: Option<&SandboxCheckpointCapture>,
    equal: bool,
) -> bool {
    equal <==> (current is None && next is None)
        || (current is Some && next is Some
            && checkpoint_capture_fields(current->0) == checkpoint_capture_fields(next->0)
            && exact_runtime_binding_fields(&current->0.runtime) == exact_runtime_binding_fields(&next->0.runtime)
            && checkpoint_work_fields(&current->0.work) == checkpoint_work_fields(&next->0.work))
}

pub open spec fn checkpoint_save_metadata_rule(
    current_capture: Option<&SandboxCheckpointCapture>,
    next_capture: Option<&SandboxCheckpointCapture>,
    current_epoch: u64,
    next_epoch: u64,
    current_completion: Option<&str>,
    next_completion: Option<&str>,
    allowed: bool,
) -> bool {
    let completion = |value: Option<&str>| match value {
        None => None,
        Some(time) => Some(time@),
    };
    allowed <==> current_epoch == next_epoch
        && checkpoint_capture_preservation_rule(current_capture, next_capture, true)
        && completion(current_completion) == completion(next_completion)
}


pub open spec fn checkpoint_cooldown_rule(
    now: Option<u64>, completed: Option<Option<u64>>, ready: bool,
) -> bool {
    ready == (now is Some
        && (completed is None || (completed->0 is Some && now->0 as int - completed->0->0 as int >= 120)))
}

pub open spec fn checkpoint_admission_rule(
    status: SandboxStatus, capture: Option<&SandboxCheckpointCapture>, allowed: bool,
) -> bool {
    allowed == (status is Active && capture is None)
}

pub open spec fn checkpoint_work_due_rule(work: &CheckpointCaptureWork, now: &str, due: bool) -> bool {
    due == (!strict_byte_order(now.spec_bytes(), encode_utf8(work.ready_at@))
        && (work.lease is Some ==> !strict_byte_order(now.spec_bytes(), encode_utf8(work.lease->0.expires_at@))))
}

pub open spec fn checkpoint_work_owner_rule(
    work: &CheckpointCaptureWork, holder: &str, fence: u64, owned: bool,
) -> bool {
    owned == (work.lease is Some && work.lease->0.holder@ == holder@ && work.lease->0.fence == fence)
}

pub open spec fn checkpoint_work_claim_rule(
    before: &CheckpointCaptureWork, after: &CheckpointCaptureWork,
    holder: String, now: &str, expires_at: String, result: Result<(), SandboxModelError>,
) -> bool {
    let admitted = (exists|index: int| 0 <= index < holder@.len() && !(#[trigger] holder@[index]).is_whitespace())
        && strict_byte_order(now.spec_bytes(), encode_utf8(expires_at@))
        && checkpoint_work_due_rule(before, now, true) && before.next_fence < u64::MAX;
    match result {
        Ok(()) => admitted
            && after.ready_at@ == before.ready_at@ && after.attempts == before.attempts
            && after.next_fence as int == before.next_fence as int + 1
            && after.lease is Some && after.lease->0.holder@ == holder@
            && after.lease->0.fence == before.next_fence && after.lease->0.expires_at@ == expires_at@,
        Err(SandboxModelError::InvalidValue { field }) => !admitted
            && field@ == "sandbox.checkpoint_capture"@ && checkpoint_work_fields(after) == checkpoint_work_fields(before),
        _ => false,
    }
}

pub open spec fn checkpoint_work_retry_rule(
    before: &CheckpointCaptureWork, after: &CheckpointCaptureWork,
    holder: &str, fence: u64, ready_at: String, result: Result<(), SandboxModelError>,
) -> bool {
    let admitted = checkpoint_work_owner_rule(before, holder, fence, true) && before.attempts < u32::MAX;
    match result {
        Ok(()) => admitted
            && after.next_fence == before.next_fence
            && after.attempts as int == before.attempts as int + 1
            && after.ready_at@ == ready_at@ && after.lease is None,
        Err(SandboxModelError::InvalidValue { field }) => !admitted
            && field@ == "sandbox.checkpoint_capture"@ && checkpoint_work_fields(after) == checkpoint_work_fields(before),
        _ => false,
    }
}


pub open spec fn checkpoint_writer_renewal_rule(
    status: SandboxStatus, phase: SandboxCheckpointCapturePhase,
    updated_at: &str, lease: &SandboxWorkLease, at: &str, replacement: &str, allowed: bool,
) -> bool {
    let expiry = encode_utf8(lease.expires_at@);
    allowed == (status is Active && phase is Capture
        && !strict_byte_order(at.spec_bytes(), updated_at.spec_bytes())
        && strict_byte_order(at.spec_bytes(), expiry)
        && strict_byte_order(expiry, replacement.spec_bytes())
        && exists |parsed: u64| #[trigger] utc_text_result(replacement, Some(parsed)))
}

} // verus!
