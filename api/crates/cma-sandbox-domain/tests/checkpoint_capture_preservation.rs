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

#[test]
fn checkpoint_cooldown_requires_a_full_interval() {
    use cma_sandbox_domain::checkpoint_capture_records::checkpoint_cooldown_elapsed;
    assert!(!checkpoint_cooldown_elapsed(None, None));
    assert!(checkpoint_cooldown_elapsed(Some(0), None));
    assert!(!checkpoint_cooldown_elapsed(Some(120), Some(None)));
    assert!(!checkpoint_cooldown_elapsed(Some(129), Some(Some(10))));
    assert!(checkpoint_cooldown_elapsed(Some(130), Some(Some(10))));
    assert!(!checkpoint_cooldown_elapsed(Some(u64::MAX), Some(Some(u64::MAX - 119))));
    assert!(checkpoint_cooldown_elapsed(Some(u64::MAX), Some(Some(u64::MAX - 120))));
}

#[test]
fn checkpoint_writer_custody_prevents_resource_admission() {
    use cma_sandbox_domain::checkpoint_capture_records::checkpoint_allows_admission;
    use cma_sandbox_domain::status::SandboxStatus;
    let capture: SandboxCheckpointCapture = serde_json::from_value(serde_json::json!({
        "capture_id": "capture", "started_at": "time",
        "runtime": {"runtime_id": "handle", "runtime_version": "image", "bound_at": "time"},
        "checkpoint_epoch": 1, "phase": "resume_writers",
        "work": {"ready_at": "time", "next_fence": 1, "attempts": 0}
    })).unwrap();
    assert!(checkpoint_allows_admission(SandboxStatus::Active, None));
    assert!(!checkpoint_allows_admission(SandboxStatus::Active, Some(&capture)));
    assert!(!checkpoint_allows_admission(SandboxStatus::Paused, None));
    assert!(!checkpoint_allows_admission(SandboxStatus::Retiring, Some(&capture)));
}

#[test]
fn checkpoint_writer_lease_uses_exact_expiry_and_retries() {
    use cma_sandbox_domain::SandboxModelError;
    let refusal = Err(SandboxModelError::InvalidValue {
        field: "sandbox.checkpoint_capture",
    });
    let mut work = CheckpointCaptureWork::new("b".into());
    let initial = work.clone();
    assert_eq!(work.next_fence, 1);
    assert_eq!(work.attempts, 0);
    assert!(work.lease.is_none());
    assert_eq!(work.claim("\u{2003}".into(), "b", "c".into()), refusal);
    assert_eq!(work, initial);
    assert!(!work.is_due("a"));
    assert_eq!(work.claim("reader".into(), "b", "b".into()), refusal);
    assert_eq!(work, initial);
    assert_eq!(work.claim("reader".into(), "b", "c".into()), Ok(()));
    assert!(work.owns("reader", 1));
    assert!(!work.owns("reader", 2));
    assert!(!work.is_due("b"));
    assert!(work.is_due("c"));
    assert_eq!(work.claim("other".into(), "b", "d".into()), refusal);
    assert!(work.owns("reader", 1));
    let mut takeover = work.clone();
    assert_eq!(takeover.claim("other".into(), "c", "d".into()), Ok(()));
    assert!(takeover.owns("other", 2));
    assert!(!takeover.owns("reader", 1));
    let claimed = work.clone();
    assert_eq!(work.retry("other", 1, "d".into()), refusal);
    assert_eq!(work, claimed);
    work.attempts = u32::MAX;
    let exhausted = work.clone();
    assert_eq!(work.retry("reader", 1, "d".into()), refusal);
    assert_eq!(work, exhausted);
    work.attempts = 0;
    assert_eq!(work.retry("reader", 1, "d".into()), Ok(()));
    assert_eq!(work.ready_at, "d");
    assert_eq!(work.attempts, 1);
    assert_eq!(work.next_fence, 2);
    assert!(work.lease.is_none());
    work.next_fence = u64::MAX;
    let exhausted = work.clone();
    assert_eq!(work.claim("reader".into(), "d", "e".into()), refusal);
    assert_eq!(work, exhausted);
}

#[test]
fn checkpoint_renewal_refuses_at_expiry_and_requires_later_valid_time() {
    use cma_sandbox_domain::checkpoint_capture_records::checkpoint_writer_can_renew;
    use cma_sandbox_domain::status::SandboxStatus;

    let updated = "2026-01-01T00:00:04Z";
    let lease = SandboxWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: "2026-01-01T00:00:06Z".into(),
    };
    let renewed = "2026-01-01T00:00:07Z";
    let admission = |status, phase, at, expires_at| {
        checkpoint_writer_can_renew(status, phase, updated, &lease, at, expires_at)
    };
    use SandboxCheckpointCapturePhase::{Capture, ResumeWriters};
    use SandboxStatus::{Active, Paused};
    assert!(admission(Active, Capture, updated, renewed));
    assert!(admission(Active, Capture, "2026-01-01T00:00:05Z", renewed));
    assert!(!admission(Active, Capture, "2026-01-01T00:00:03Z", renewed));
    assert!(!admission(Active, Capture, &lease.expires_at, renewed));
    assert!(!admission(Active, Capture, updated, &lease.expires_at));
    assert!(!admission(Active, Capture, updated, "invalid"));
    assert!(!admission(Paused, Capture, updated, renewed));
    assert!(!admission(Active, ResumeWriters, updated, renewed));
}

#[test]
fn checkpoint_claim_requires_exact_custody_before_expiry() {
    let mut work = CheckpointCaptureWork::new("1970-01-01T00:00:00Z".into());
    assert!(!work.writer_claim_is_live("member", 1, 1));
    work.claim(
        "member".into(),
        "1970-01-01T00:00:00Z",
        "1970-01-01T00:00:02Z".into(),
    )
    .unwrap();
    assert!(work.writer_claim_is_live("member", 1, 1));
    assert!(!work.writer_claim_is_live("other", 1, 1));
    assert!(!work.writer_claim_is_live("member", 2, 1));
    assert!(!work.writer_claim_is_live("member", 1, 2));
    work.lease.as_mut().unwrap().expires_at = "malformed".into();
    assert!(!work.writer_claim_is_live("member", 1, 1));
}

#[test]
fn writer_resume_releases_only_the_admitted_claim() {
    use cma_sandbox_domain::SandboxModelError;

    let mut capture: SandboxCheckpointCapture = serde_json::from_value(serde_json::json!({
        "capture_id": "capture",
        "started_at": "1970-01-01T00:00:00Z",
        "runtime": {"runtime_id": "handle", "runtime_version": "image", "bound_at": "time"},
        "checkpoint_epoch": 7,
        "phase": "capture",
        "work": {
            "ready_at": "1970-01-01T00:00:00Z",
            "next_fence": 4,
            "attempts": 2,
            "lease": {"holder": "member", "fence": 3, "expires_at": "1970-01-01T00:00:02Z"}
        }
    }))
    .unwrap();
    let original = capture.clone();
    let release_at = "1970-01-01T00:00:01Z";
    assert_eq!(
        capture.begin_writer_resume("member", 2, release_at.into()),
        Err(SandboxModelError::invalid_value(
            "sandbox.checkpoint_capture"
        ))
    );
    assert_eq!(capture, original);
    capture
        .begin_writer_resume("member", 3, release_at.into())
        .unwrap();
    assert_eq!(capture.phase, SandboxCheckpointCapturePhase::ResumeWriters);
    assert_eq!(capture.work.ready_at, release_at);
    assert_eq!(capture.work.attempts, 0);
    assert!(capture.work.lease.is_none());
    assert_eq!(capture.work.next_fence, 4);
    assert_eq!(capture.capture_id, original.capture_id);
    assert_eq!(capture.started_at, original.started_at);
    assert_eq!(capture.runtime, original.runtime);
    assert_eq!(capture.checkpoint_epoch, original.checkpoint_epoch);
}

#[test]
fn checkpoint_reader_preserves_the_original_live_record() {
    use cma_sandbox_domain::checkpoint_capture_records::live_checkpoint_capture;

    let capture = SandboxCheckpointCapture {
        capture_id: "capture".into(),
        started_at: "1970-01-01T00:00:00Z".into(),
        runtime: RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            provision_generation: Some(1),
            bound_at: "1970-01-01T00:00:00Z".into(),
        },
        checkpoint_epoch: 4,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: "1970-01-01T00:00:00Z".into(),
            next_fence: 6,
            attempts: 3,
            lease: Some(SandboxWorkLease {
                holder: "member".into(),
                fence: 5,
                expires_at: "1970-01-01T00:00:02Z".into(),
            }),
        },
    };
    let at = "1970-01-01T00:00:01Z";
    let selected = live_checkpoint_capture(Some(&capture), "member", 5, at).unwrap();
    assert!(std::ptr::eq(selected, &capture));
    assert!(live_checkpoint_capture(None, "member", 5, at).is_none());
    assert!(live_checkpoint_capture(Some(&capture), "member", 4, at).is_none());
    assert!(live_checkpoint_capture(Some(&capture), "other", 5, at).is_none());
    assert!(live_checkpoint_capture(Some(&capture), "member", 5, "invalid").is_none());
    assert!(
        live_checkpoint_capture(Some(&capture), "member", 5, "1970-01-01T00:00:02Z",).is_none()
    );
}

#[test]
fn checkpoint_history_checks_legacy_pair_before_accepting_epochs() {
    use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
    use cma_sandbox_domain::checkpoint::{SandboxCheckpointHistory, SandboxCheckpointRef};
    use cma_sandbox_domain::SandboxModelError;

    let checkpoint = |epoch| {
        SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch,
                object_reference: format!("checkpoint-{epoch}"),
                sha256: "c".repeat(64),
                writers: WriterState::Held,
            },
            &[],
            "2026-01-02T03:04:05Z",
        )
        .unwrap()
    };
    let invalid = Err(SandboxModelError::invalid_value("sandbox.checkpoint"));
    let older = checkpoint(1);
    let newer = checkpoint(2);
    let mut history = SandboxCheckpointHistory::default();
    assert_eq!(history.validate(), Ok(()));
    history.previous = Some(older.clone());
    assert_eq!(history.validate(), invalid);

    history.latest = Some(newer.clone());
    assert_eq!(history.validate(), Ok(()));
    history.previous.as_mut().unwrap().manifest_sha256.clear();
    assert_eq!(history.validate(), invalid);

    history.previous = Some(newer.clone());
    assert_eq!(history.validate(), invalid);
    history.latest = Some(older);
    assert_eq!(history.validate(), invalid);

    history.latest = Some(newer);
    history.previous = None;
    assert_eq!(history.validate(), Ok(()));
    history.latest.as_mut().unwrap().manifest_sha256.clear();
    assert_eq!(history.validate(), invalid);
}

#[test]
fn checkpoint_publication_preserves_legacy_pair_on_replay_and_refusal() {
    use cma_runtime_wire::checkpoint::{CheckpointReceipt, WriterState};
    use cma_sandbox_domain::checkpoint::{
        SandboxCheckpointHistory, SandboxCheckpointPublication, SandboxCheckpointRef,
    };
    use cma_sandbox_domain::SandboxModelError;

    let checkpoint = |epoch, object_reference: &str| {
        SandboxCheckpointRef::seal(
            &CheckpointReceipt {
                epoch,
                object_reference: object_reference.into(),
                sha256: "d".repeat(64),
                writers: WriterState::Held,
            },
            &[],
            "2026-01-02T03:04:05Z",
        )
        .unwrap()
    };
    let older = checkpoint(1, "archive-old");
    let latest = checkpoint(2, "archive-latest");
    let replacement = checkpoint(3, "archive-new");
    let mut history = SandboxCheckpointHistory {
        latest: Some(latest.clone()),
        previous: Some(older.clone()),
    };
    let before = history.clone();
    let invalid = Err(SandboxModelError::invalid_value("sandbox.checkpoint"));

    assert_eq!(
        history.publish(latest.clone()),
        Ok(SandboxCheckpointPublication::Replayed)
    );
    assert_eq!(history, before);
    assert_eq!(history.publish(checkpoint(2, "different-archive")), invalid);
    assert_eq!(history, before);
    assert_eq!(history.publish(older.clone()), invalid);
    assert_eq!(history, before);
    let mut malformed = replacement.clone();
    malformed.manifest_sha256.clear();
    assert_eq!(history.publish(malformed), invalid);
    assert_eq!(history, before);
    assert_eq!(
        history.publish(replacement.clone()),
        Ok(SandboxCheckpointPublication::Published {
            evicted: vec![older, latest]
        }),
    );
    assert_eq!(history.latest.as_ref(), Some(&replacement));
    assert_eq!(history.previous, None);
}
