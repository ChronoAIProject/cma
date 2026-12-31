use cma_sandbox_domain::checkpoint_capture_records::{checkpoint_allows_admission, checkpoint_cooldown_elapsed};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::checkpoint_capture_records::{
    checkpoint_capture_preserved, checkpoint_save_metadata_preserved, CheckpointCaptureWork,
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

pub fn check_checkpoint_save_metadata(
    current: Option<&SandboxCheckpointCapture>,
    next: Option<&SandboxCheckpointCapture>,
    current_epoch: u64,
    next_epoch: u64,
    current_completion: Option<&str>,
    next_completion: Option<&str>,
) {
    let allowed = checkpoint_save_metadata_preserved(
        current, next, current_epoch, next_epoch, current_completion, next_completion,
    );
    assert(allowed ==> current_epoch == next_epoch); // checks checkpoint_save_metadata_rule with checkpoint_capture_preservation_client::check_checkpoint_save_metadata in checkpoint_capture_preservation::ordinary_save_preserves_epoch_and_exact_completion
    assert(allowed ==> (current is None) == (next is None));
    assert(allowed ==> (current_completion is None) == (next_completion is None));
    assert(allowed && current_completion is Some && next_completion is Some
        ==> current_completion->0@ == next_completion->0@);
    let exact = checkpoint_save_metadata_preserved(None, None, 7, 7, Some("at"), Some("at"));
    let changed_epoch = checkpoint_save_metadata_preserved(None, None, 7, 8, Some("at"), Some("at"));
    let removed_completion = checkpoint_save_metadata_preserved(None, None, 7, 7, Some("at"), None);
    assert(exact && !changed_epoch && !removed_completion);
}


pub fn check_checkpoint_cooldown(now: Option<u64>, completed: Option<Option<u64>>) {
    let ready = checkpoint_cooldown_elapsed(now, completed);
    assert(ready ==> now is Some); // checks checkpoint_cooldown_rule with checkpoint_capture_preservation_client::check_checkpoint_cooldown in checkpoint_capture_preservation::checkpoint_cooldown_requires_a_full_interval
    let early = checkpoint_cooldown_elapsed(Some(119), Some(Some(0)));
    let at_boundary = checkpoint_cooldown_elapsed(Some(120), Some(Some(0)));
    let no_completion = checkpoint_cooldown_elapsed(Some(0), None);
    let invalid_stored = checkpoint_cooldown_elapsed(Some(120), Some(None));
    assert(!early && at_boundary && no_completion && !invalid_stored);
}

pub fn check_checkpoint_admission(capture: &SandboxCheckpointCapture, status: SandboxStatus) {
    let held = checkpoint_allows_admission(status, Some(capture));
    assert(!held); // checks checkpoint_admission_rule with checkpoint_capture_preservation_client::check_checkpoint_admission in checkpoint_capture_preservation::checkpoint_writer_custody_prevents_resource_admission
    let idle = checkpoint_allows_admission(SandboxStatus::Active, None);
    let paused = checkpoint_allows_admission(SandboxStatus::Paused, None);
    assert(idle && !paused);
}

} // verus!
