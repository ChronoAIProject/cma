use cma_sandbox_domain::checkpoint_capture_records::{
    checkpoint_capture_preserved, CheckpointCaptureWork,
    SandboxCheckpointCapture, SandboxCheckpointCapturePhase,
};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use vstd::prelude::*;

verus! {

pub fn check_checkpoint_capture_preservation(
    left: &SandboxCheckpointCapture, right: &SandboxCheckpointCapture,
) {
    let preserved = checkpoint_capture_preserved(Some(left), Some(right));
    assert(preserved ==> left.work.next_fence == right.work.next_fence); // checks checkpoint_capture_preservation_rule with checkpoint_capture_preservation_client::check_checkpoint_capture_preservation in checkpoint_capture_preservation::foreground_capture_preserves_original_writer_debt
    assert(preserved ==> left.phase == right.phase && left.checkpoint_epoch == right.checkpoint_epoch);
    assert(preserved ==> left.runtime.bound_at@ == right.runtime.bound_at@);
    assert(preserved ==> (left.work.lease is None) == (right.work.lease is None));
    let original = SandboxCheckpointCapture {
        capture_id: "capture".to_owned(), started_at: "at".to_owned(),
        runtime: RuntimeBinding {
            boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
            provision_generation: Some(1), bound_at: "at".to_owned(),
        },
        checkpoint_epoch: 1, phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: "at".to_owned(), next_fence: 1, attempts: 0, lease: None,
        },
    };
    let unchanged = checkpoint_capture_preserved(Some(&original), Some(&original));
    let absent = checkpoint_capture_preserved(Some(&original), None);
    let empty = checkpoint_capture_preserved(None, None);
    assert(unchanged && empty && !absent);
}

} // verus!
