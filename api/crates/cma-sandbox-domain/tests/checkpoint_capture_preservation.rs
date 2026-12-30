use cma_sandbox_domain::checkpoint_capture_records::{
    checkpoint_capture_preserved, CheckpointCaptureWork, SandboxCheckpointCapture,
    SandboxCheckpointCapturePhase,
};
use cma_sandbox_domain::provision::SandboxWorkLease;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;

#[test]
fn foreground_capture_preserves_original_writer_debt() {
    let original = SandboxCheckpointCapture {
        capture_id: "capture".into(),
        started_at: "at".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot".into()),
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(1),
            bound_at: "at".into(),
        },
        checkpoint_epoch: 1,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: "at".into(),
            next_fence: 3,
            attempts: 2,
            lease: Some(SandboxWorkLease {
                holder: "member".into(),
                fence: 2,
                expires_at: "expiry".into(),
            }),
        },
    };
    assert!(checkpoint_capture_preserved(None, None));
    assert!(checkpoint_capture_preserved(
        Some(&original),
        Some(&original.clone())
    ));
    assert!(!checkpoint_capture_preserved(Some(&original), None));
    assert!(!checkpoint_capture_preserved(None, Some(&original)));
    let changes: [fn(&mut SandboxCheckpointCapture); 11] = [
        |record| record.capture_id.push('x'),
        |record| record.started_at.push('x'),
        |record| record.checkpoint_epoch += 1,
        |record| record.phase = SandboxCheckpointCapturePhase::ResumeWriters,
        |record| record.runtime.bound_at.push('x'),
        |record| record.runtime.boot_id = None,
        |record| record.work.ready_at.push('x'),
        |record| record.work.next_fence += 1,
        |record| record.work.attempts += 1,
        |record| record.work.lease.as_mut().unwrap().fence += 1,
        |record| record.work.lease = None,
    ];
    for change in changes {
        let mut next = original.clone();
        change(&mut next);
        assert_ne!(original, next);
        assert!(!checkpoint_capture_preserved(Some(&original), Some(&next)));
    }
}

#[test]
fn ordinary_save_preserves_epoch_and_exact_completion() {
    use cma_sandbox_domain::checkpoint_capture_records::checkpoint_save_metadata_preserved;

    let completed = Some("2026-12-30T10:00:00Z");
    assert!(checkpoint_save_metadata_preserved(
        None, None, 7, 7, completed, completed
    ));
    assert!(checkpoint_save_metadata_preserved(
        None, None, 7, 7, None, None
    ));
    assert!(!checkpoint_save_metadata_preserved(
        None, None, 7, 8, completed, completed
    ));
    assert!(!checkpoint_save_metadata_preserved(
        None, None, 7, 7, completed, None
    ));
    assert!(!checkpoint_save_metadata_preserved(
        None, None, 7, 7, None, completed
    ));
    assert!(!checkpoint_save_metadata_preserved(
        None,
        None,
        7,
        7,
        completed,
        Some("2026-12-30T10:00:00+00:00"),
    ));
}
