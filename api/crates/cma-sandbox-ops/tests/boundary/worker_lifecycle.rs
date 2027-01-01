use cma_sandbox_ops::worker::lifecycle::{pause_rules::*, revive::*, update_quiescence::*};

#[test]
fn pause_publication_rule() {
    let binding = PauseBinding {
        runtime_id: "runtime",
        runtime_version: "recorded-image",
        boot_id: Some("boot"),
        generation: Some(7),
        bound_at: "2026-09-05T00:00:00Z",
    };
    assert!(pause_publication_allowed(
        true,
        Some(binding),
        binding,
        Some("home"),
        "home"
    ));
    assert!(!pause_publication_allowed(
        false,
        Some(binding),
        binding,
        Some("home"),
        "home"
    ));
    assert!(!pause_publication_allowed(
        true,
        None,
        binding,
        Some("home"),
        "home"
    ));
    assert!(!pause_publication_allowed(
        true,
        Some(binding),
        binding,
        None,
        "home"
    ));
    assert!(!pause_publication_allowed(
        true,
        Some(binding),
        binding,
        Some("other"),
        "home"
    ));
    for different in [
        PauseBinding {
            runtime_id: "another",
            ..binding
        },
        PauseBinding {
            runtime_version: "released-image",
            ..binding
        },
        PauseBinding {
            boot_id: None,
            ..binding
        },
        PauseBinding {
            generation: Some(8),
            ..binding
        },
        PauseBinding {
            bound_at: "2026-09-05T00:00:01Z",
            ..binding
        },
    ] {
        assert!(!pause_publication_allowed(
            true,
            Some(different),
            binding,
            Some("home"),
            "home"
        ));
    }
}

#[test]
fn cancelled_pause_rule() {
    let target = || CancelledPauseTarget {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        boot_id: "boot",
        generation: 7,
        home_identity: "home",
    };
    let observed = || CancelledPauseObservation {
        sandbox_id: "sandbox",
        pausing: true,
        runtime_id: "runtime",
        boot_id: Some("boot"),
        generation: Some(7),
        home_identity: Some("home"),
    };
    assert!(cancelled_pause_allowed(observed(), target()));
    for foreign in [
        CancelledPauseObservation {
            sandbox_id: "another",
            ..observed()
        },
        CancelledPauseObservation {
            pausing: false,
            ..observed()
        },
        CancelledPauseObservation {
            runtime_id: "another",
            ..observed()
        },
        CancelledPauseObservation {
            boot_id: Some("successor"),
            ..observed()
        },
        CancelledPauseObservation {
            boot_id: None,
            ..observed()
        },
        CancelledPauseObservation {
            generation: Some(8),
            ..observed()
        },
        CancelledPauseObservation {
            home_identity: Some("another"),
            ..observed()
        },
    ] {
        assert!(!cancelled_pause_allowed(foreign, target()));
    }
}

#[test]
fn revive_recorded_image_rule() {
    assert_eq!(
        select_recorded_image(Some("recorded"), "recorded"),
        Some("recorded")
    );
    assert_eq!(select_recorded_image(Some("recorded"), "released"), None);
    assert_eq!(select_recorded_image(None, "released"), None);
}

#[test]
fn revive_generation_rule() {
    assert!(admits_successor("recorded", 7, 8));
    assert!(admits_successor("recorded", u64::MAX - 1, u64::MAX));
    assert!(!admits_successor("recorded", u64::MAX, u64::MAX));
    assert!(!admits_successor("recorded", 7, 6));
    assert!(!admits_successor("", 7, 8));
}

#[test]
fn stopped_predecessor_rule() {
    let source = || RetainedSource {
        uid: "sandbox-uid",
        generation: 7,
        home_identity: Some("home"),
        image: Some("recorded"),
    };
    let observed = || StoppedPredecessor {
        uid: "sandbox-uid",
        generation: 7,
        home_identity: "home",
        image: "recorded",
        resource_version: "v1",
    };
    assert!(stopped_predecessor_matches(source(), observed()));
    for foreign in [
        StoppedPredecessor {
            uid: "successor",
            ..observed()
        },
        StoppedPredecessor {
            generation: 8,
            ..observed()
        },
        StoppedPredecessor {
            home_identity: "another",
            ..observed()
        },
        StoppedPredecessor {
            image: "released",
            ..observed()
        },
        StoppedPredecessor {
            resource_version: "",
            ..observed()
        },
    ] {
        assert!(!stopped_predecessor_matches(source(), foreign));
    }
    assert!(!stopped_predecessor_matches(
        RetainedSource {
            home_identity: None,
            ..source()
        },
        observed()
    ));
    assert!(!stopped_predecessor_matches(
        RetainedSource {
            image: None,
            ..source()
        },
        observed()
    ));
}

#[test]
fn update_quiescence_rule() {
    assert!(admits_update_quiescence(
        true, "sandbox", "sandbox", true, true, true
    ));
    assert!(!admits_update_quiescence(
        false, "sandbox", "sandbox", true, true, true
    ));
    assert!(!admits_update_quiescence(
        true, "another", "sandbox", true, true, true
    ));
    assert!(!admits_update_quiescence(
        true, "sandbox", "sandbox", false, true, true
    ));
    assert!(!admits_update_quiescence(
        true, "sandbox", "sandbox", true, false, true
    ));
    assert!(!admits_update_quiescence(
        true, "sandbox", "sandbox", true, true, false
    ));
}

#[test]
fn revive_successor_preserves_the_original_request() {
    use layer3_adapter::{RuntimeAdoptionRequest, RuntimeHandle, SandboxSpec};

    let (sandbox, _) = super::runtime_authority_fixture();
    let source = RuntimeAdoptionRequest::new(
        1,
        RuntimeHandle::new("original-runtime"),
        SandboxSpec {
            runtime_image: Some("recorded-image".into()),
            reaches: vec!["old-scope".into()],
            home_volume: sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .map(Box::new),
            ..SandboxSpec::default()
        },
    )
    .with_expected_image("recorded-image");
    let successor = retained_revive_successor(&sandbox, &source, 2);
    assert_eq!(
        successor.spec.runtime_image.as_deref(),
        Some("recorded-image")
    );
    assert_eq!(successor.expected_image.as_deref(), Some("recorded-image"));
    assert_eq!(successor.spec.home_volume, source.spec.home_volume);
    assert_eq!(successor.handle, RuntimeHandle::new("original-runtime"));
    assert_eq!(successor.generation, 2);
    assert!(successor.spec.reaches.is_empty());
    let mut expected = source;
    expected.generation = 2;
    expected.spec.reaches.clear();
    assert_eq!(successor, expected);
}

#[test]
fn retained_pause_cancellation_preserves_the_original_runtime_and_home() {
    use cma_sandbox_ops::worker::lifecycle::pause::cancelled_snapshot;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::SandboxStatus;

    let (mut sandbox, process) = super::runtime_authority_fixture();
    let original_runtime = sandbox.runtime.clone();
    let original_home = sandbox.lifecycle.home.clone();
    let at = "2026-09-05T00:00:01Z";
    let mut lease = ActiveOpLease::successor(
        None,
        "pause-operation".into(),
        MajorOpKind::PauseSandbox,
        "owner-member".into(),
        1_788_566_401_000,
    )
    .unwrap();
    sandbox.begin_pause(at.into(), None, lease.clone()).unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    let target = || CancelledPauseTarget {
        sandbox_id: sandbox.id.as_str(),
        runtime_id: "runtime-old",
        boot_id: &process.boot_id,
        generation: 1,
        home_identity: &process.home_identity,
    };
    assert!(matches!(
        cancelled_snapshot(&sandbox, target(), "not-a-date"),
        Err(SandboxStoreError::Conflict)
    ));
    let resumed = cancelled_snapshot(&sandbox, target(), at).unwrap();
    assert_eq!(resumed.status, SandboxStatus::Active);
    assert_eq!(resumed.runtime, original_runtime);
    assert_eq!(resumed.lifecycle.home, original_home);
    assert_eq!(resumed.operation_lease(), Some(&lease));
    assert!(resumed.lifecycle.home_recovery.is_none());
    assert!(matches!(
        cancelled_snapshot(
            &sandbox,
            CancelledPauseTarget {
                boot_id: "new-boot",
                ..target()
            },
            at
        ),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn retained_pause_publication_binds_receipt_and_preserves_the_home() {
    use cma_sandbox_ops::worker::lifecycle::pause::prepare_pause_publication;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox::SandboxStatus;

    let (mut sandbox, process) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.clone().unwrap();
    let home = sandbox.lifecycle.home.clone();
    let at = "2026-09-05T00:00:01Z";
    let lease = ActiveOpLease::successor(
        None,
        "pause-operation".into(),
        MajorOpKind::PauseSandbox,
        "owner-member".into(),
        1_788_566_401_000,
    )
    .unwrap();
    sandbox.begin_pause(at.into(), None, lease.clone()).unwrap();

    let paused = prepare_pause_publication(&sandbox, &binding, &process.home_identity, at).unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(
        paused.lifecycle.suspended_runtime.as_deref(),
        Some(&binding)
    );
    assert_eq!(paused.lifecycle.home, home);
    assert_eq!(sandbox.status, SandboxStatus::Pausing);
    assert!(matches!(
        prepare_pause_publication(&sandbox, &binding, "other-home", at),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        prepare_pause_publication(
            &sandbox,
            &binding,
            &process.home_identity,
            "2026-09-05T00:01:01Z"
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn quiescence_mutation_refuses_an_active_sandbox_without_an_update_lease() {
    use layer2_core::sandbox::{SandboxStoreError, SandboxUnpublishedRecoveryQuiescence};

    let (sandbox, process) = super::runtime_authority_fixture();
    let receipt = SandboxUnpublishedRecoveryQuiescence {
        operation_id: "update".into(),
        runtime_id: "runtime-old".into(),
        runtime_generation: 1,
        home_identity: process.home_identity,
        boot_id: Some(process.boot_id),
        provider_plan_sha256: "a".repeat(64),
        runtime_process_absent: true,
        conversations: Vec::new(),
        completed_at: "2026-09-05T00:00:00Z".into(),
    };
    assert!(matches!(
        prepare_quiescence_mutation(&sandbox, receipt, "2026-09-05T00:00:01Z".into()),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn pause_authority_rule() {
    assert!(pause_authority_matches(
        true, "sandbox", "sandbox", true, true, true
    ));
    assert!(!pause_authority_matches(
        false, "sandbox", "sandbox", true, true, true
    ));
    assert!(!pause_authority_matches(
        true, "another", "sandbox", true, true, true
    ));
    assert!(!pause_authority_matches(
        true, "sandbox", "sandbox", false, true, true
    ));
    assert!(!pause_authority_matches(
        true, "sandbox", "sandbox", true, false, true
    ));
    assert!(!pause_authority_matches(
        true, "sandbox", "sandbox", true, true, false
    ));
}

#[test]
fn revive_authority_rule() {
    assert!(revive_authority_matches(
        true, "sandbox", "sandbox", 7, 7, 7, false
    ));
    assert!(!revive_authority_matches(
        false, "sandbox", "sandbox", 7, 7, 7, false
    ));
    assert!(!revive_authority_matches(
        true, "another", "sandbox", 7, 7, 7, false
    ));
    assert!(!revive_authority_matches(
        true, "sandbox", "sandbox", 6, 7, 7, false
    ));
    assert!(!revive_authority_matches(
        true, "sandbox", "sandbox", 7, 7, 8, false
    ));
    assert!(!revive_authority_matches(
        true, "sandbox", "sandbox", 7, 7, 7, true
    ));
}

#[test]
fn predecessor_store_errors_keep_their_exact_refusal() {
    use cma_operation_runner::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::SandboxStoreError;
    use std::time::Duration;

    for error in super::retained_control::sandbox_store_errors_except_conflict()
        .into_iter()
        .chain([SandboxStoreError::Conflict])
    {
        let expected = match &error {
            SandboxStoreError::Conflict | SandboxStoreError::NotFound => PhaseBError::CustodyLost,
            SandboxStoreError::RetainedRuntimeUnverified => PhaseBError::RetainedRuntimeUnverified,
            SandboxStoreError::Unavailable(_) => PhaseBError::RetryAfter(Duration::from_secs(1)),
            _ => PhaseBError::Fatal,
        };
        assert_eq!(observe_predecessor_store_error(error), expected);
    }
}

#[test]
fn predecessor_fallback_requires_original_uid_handle_and_new_boot() {
    assert!(predecessor_controller_matches(
        "original-uid",
        "original-uid"
    ));
    assert!(!predecessor_controller_matches("original-uid", "new-uid"));
    for (handle, boot, running, expected) in [
        ("runtime", "new", true, true),
        ("runtime", "old", true, false),
        ("other", "new", true, false),
        ("runtime", "new", false, false),
    ] {
        assert_eq!(
            predecessor_replacement_boot("runtime", "old", handle, boot, running),
            expected
        );
    }
}
