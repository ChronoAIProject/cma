use crate::runtime_binding::exact_runtime_binding_fields;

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

} // verus!
