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

} // verus!
