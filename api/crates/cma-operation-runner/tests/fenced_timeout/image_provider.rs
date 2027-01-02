use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_boot_admission, image_boot_observation, image_credential_source_matches,
    image_launch_permit, image_optional_credential_authority_matches, image_physical_stop,
    image_provider_replay, image_provider_replay_scope, image_reopen_authority,
    image_reopen_context, image_reopen_dispatch, image_reopen_lease, image_reopen_material,
    image_rollback_authority, image_stopped_identity, image_stopped_read, image_takeover_anchor,
    image_takeover_original, image_takeover_original_read, image_takeover_receiver,
    image_takeover_recovery, image_takeover_source, ImageBootObservation, ImageBootStep,
    ImageCredentialAuthority, ImageCredentialSource, ImageProviderReplayLeg as Leg,
    ImageProviderReplayRead as Read, ImageProviderReplayStep as Step, ImageReopenAttempt,
    ImageReopenMaterialRead, ImageReopenMaterialStep, ImageStoppedIdentity, ImageStoppedRead,
    ImageStoppedStep, ImageTakeoverDispatch, ImageTakeoverHome, ImageTakeoverOriginalRead,
    ImageTakeoverReceiver, ImageTakeoverSource,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    LaunchSource, PermitPin, TransitionPin,
};
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
};
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    runtime_binding::RuntimeBinding,
};

#[test]
fn rollback_replay_preserves_anchor_priority_and_exact_permit() {
    assert!(matches!(
        image_provider_replay::<u64>(Read::Start(OpExecPhase::Executing)),
        Step::ReadExecutingTarget
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::Start(OpExecPhase::FencingRollback)),
        Step::ReadAnchorReservation
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::AnchorReservation { present: true }),
        Step::ReadAnchorPermit
    ));
    assert!(matches!(
        image_provider_replay::<u64>(Read::AnchorReservation { present: false }),
        Step::ReadRollbackTarget
    ));
    for observed in [
        Confirmed::Applied(None),
        Confirmed::Replayed(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        assert!(matches!(
            image_provider_replay::<u64>(Read::AnchorPermit(observed)),
            Step::ReadRollbackTarget
        ));
        assert!(matches!(
            image_provider_replay::<u64>(Read::TargetPermit(observed)),
            Step::Done(None)
        ));
    }
    for observed in [
        Confirmed::Applied(Some(73u64)),
        Confirmed::Replayed(Some(73)),
    ] {
        assert!(matches!(
            image_provider_replay(Read::AnchorPermit(observed)),
            Step::Done(Some((Leg::Anchor, 73)))
        ));
        assert!(matches!(
            image_provider_replay(Read::TargetPermit(observed)),
            Step::Done(Some((Leg::Target, 73)))
        ));
    }
}

#[test]
fn permit_replay_rejects_another_effect_key() {
    let permit = String::from("retained launch evidence");
    let stored_key = String::from("start_anchor");
    let replay = Some((stored_key.as_str(), &permit));
    let selected = image_provider_replay_scope(replay, "start_anchor").unwrap();
    assert!(std::ptr::eq(selected, &permit));
    assert!(image_provider_replay_scope(replay, "start_target").is_none());
    assert!(image_provider_replay_scope::<String>(None, "start_anchor").is_none());
}

fn original_binding() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some("original-boot".into()),
        runtime_id: "retained-runtime".into(),
        runtime_version: "original-image".into(),
        provision_generation: Some(10),
        bound_at: "earlier".into(),
    }
}

#[test]
fn takeover_checks_the_original_binding() {
    let original = original_binding();
    let wrong_bind_time = RuntimeBinding {
        bound_at: "later".into(),
        ..original.clone()
    };
    let missing_boot = RuntimeBinding {
        boot_id: None,
        ..original.clone()
    };
    assert!(image_takeover_original(Some(&original), &original));
    assert!(!image_takeover_original(Some(&wrong_bind_time), &original));
    assert!(!image_takeover_original(None, &original));
    assert!(matches!(
        image_takeover_source(Some(&original), Some(&wrong_bind_time), &original),
        ImageTakeoverSource::Original
    ));
    assert!(matches!(
        image_takeover_source(Some(&wrong_bind_time), Some(&original), &original),
        ImageTakeoverSource::Refused
    ));
    assert!(matches!(
        image_takeover_source(Some(&missing_boot), None, &missing_boot),
        ImageTakeoverSource::Refused
    ));
    assert!(matches!(
        image_takeover_source(None, Some(&original), &original),
        ImageTakeoverSource::ReadRecovery
    ));
    assert!(matches!(
        image_takeover_source(None, Some(&wrong_bind_time), &original),
        ImageTakeoverSource::Refused
    ));
    assert!(!image_takeover_recovery::<u8>(None));
    assert!(!image_takeover_recovery(Some(Err(7u8))));
    assert!(image_takeover_recovery::<u8>(Some(Ok(()))));
}

#[test]
fn takeover_needs_exact_home_and_new_boot() {
    let original = original_binding();
    let dispatch = ImageTakeoverDispatch {
        handle: "retained-runtime",
        sandbox: "sandbox",
        home: "home",
        boot: "new-boot",
        generation: 11,
    };
    let check = |dispatch: &_, generation, home| {
        image_takeover_receiver(true, &original, "sandbox", generation, dispatch, home)
    };
    assert!(matches!(
        check(&dispatch, Some(11), ImageTakeoverHome::Unread),
        ImageTakeoverReceiver::ReadHome
    ));
    assert!(matches!(
        check(&dispatch, None, ImageTakeoverHome::Unread),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(11),
            ImageTakeoverHome::Observed(Some("home"))
        ),
        ImageTakeoverReceiver::Grant
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(10),
            ImageTakeoverHome::Observed(Some("home"))
        ),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(
            &dispatch,
            Some(11),
            ImageTakeoverHome::Observed(Some("other-home"))
        ),
        ImageTakeoverReceiver::Refused
    ));
    assert!(matches!(
        check(&dispatch, Some(11), ImageTakeoverHome::Observed(None)),
        ImageTakeoverReceiver::Refused
    ));
    for changed in [
        ImageTakeoverDispatch {
            handle: "other-runtime",
            ..dispatch
        },
        ImageTakeoverDispatch {
            sandbox: "other-sandbox",
            ..dispatch
        },
        ImageTakeoverDispatch {
            boot: "original-boot",
            ..dispatch
        },
    ] {
        assert!(matches!(
            check(
                &changed,
                Some(11),
                ImageTakeoverHome::Observed(Some("home"))
            ),
            ImageTakeoverReceiver::Refused
        ));
    }
}

#[test]
fn takeover_requires_a_replayed_absence() {
    assert!(image_takeover_original_read::<u8>(
        ImageTakeoverOriginalRead::Anchor(None)
    ));
    assert!(!image_takeover_original_read(
        ImageTakeoverOriginalRead::Anchor(Some(7u8))
    ));
    for observed in [
        Confirmed::Applied(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
        Confirmed::Replayed(Some(3)),
    ] {
        assert!(!image_takeover_original_read(
            ImageTakeoverOriginalRead::Launch(observed)
        ));
    }
    assert!(image_takeover_original_read::<u8>(
        ImageTakeoverOriginalRead::Launch(Confirmed::Replayed(None))
    ));
    assert_eq!(image_takeover_anchor(7, Some((7, 42))), Some(42));
    assert_eq!(image_takeover_anchor(7, Some((8, 42))), None);
    assert_eq!(image_takeover_anchor::<i64>(7, None), None);
}

#[test]
fn boot_rejects_bad_home_and_preserves_status_refusal() {
    let home = Some(Ok::<_, u8>("home"));
    assert!(matches!(
        image_boot_admission(home, Some(7), OpExecPhase::Executing),
        Some(("home", 7, Leg::Target))
    ));
    assert!(matches!(
        image_boot_admission(home, Some(7), OpExecPhase::FencingRollback),
        Some(("home", 7, Leg::Anchor))
    ));
    assert!(image_boot_admission(home, None::<u8>, OpExecPhase::Executing).is_none());
    assert!(
        image_boot_admission(Some(Err::<&str, _>(5)), Some(7), OpExecPhase::Executing).is_none()
    );
    assert!(matches!(
        image_boot_observation::<()>(ImageBootObservation::Handle {
            requested: "r",
            returned: "different"
        }),
        ImageBootStep::Refused
    ));
    assert!(matches!(
        image_boot_observation::<()>(ImageBootObservation::Handle {
            requested: "r",
            returned: "r"
        }),
        ImageBootStep::ReadStatus
    ));
    let status = |validation, installation_ready, restore_pending, previous_boot, observed_boot| {
        image_boot_observation(ImageBootObservation::Status {
            validation,
            installation_ready,
            restore_pending,
            previous_boot,
            observed_boot,
        })
    };
    assert!(matches!(
        status(Err(5), false, true, Some("old"), "old"),
        ImageBootStep::InvalidStatus(5)
    ));
    assert!(matches!(
        status(Ok(()), true, false, Some("old"), "old"),
        ImageBootStep::Refused
    ));
    assert!(matches!(
        status(Ok(()), false, false, Some("old"), "new"),
        ImageBootStep::Refused
    ));
    assert!(matches!(
        status(Ok(()), true, true, Some("old"), "new"),
        ImageBootStep::Refused
    ));
    assert!(matches!(
        status(Ok(()), true, false, Some("old"), "new"),
        ImageBootStep::BindReceiver
    ));
}

#[test]
fn launch_checks_the_original_permit_and_missing_replay() {
    let transition = TransitionPin {
        operation: "operation",
        runtime: "runtime",
        generation: 7,
        action: RuntimeTransitionAction::Resume,
        uid: "uid",
        version: "version",
    };
    let predecessor = LaunchSource {
        uid: "uid",
        version: "version",
        generation: 7,
        home: "home",
        image: "image",
        request: "request",
        journal_recovery: true,
    };
    let held = PermitPin {
        transition,
        predecessor: Some(predecessor),
    };
    let changed = PermitPin {
        predecessor: Some(LaunchSource {
            request: "other-request",
            ..predecessor
        }),
        ..held
    };
    assert!(image_launch_permit(Some(held), Some(held)));
    assert!(image_launch_permit(Some(held), None));
    assert!(!image_launch_permit(None, Some(held)));
    assert!(!image_launch_permit(Some(held), Some(changed)));
}

#[test]
fn rollback_requires_physical_and_exact_retained_evidence() {
    let select = |phase, rollback_generation| {
        image_stopped_read::<u8>(ImageStoppedRead::Admission {
            phase,
            rollback_generation,
            target_generation: 8,
        })
    };
    assert!(matches!(
        select(OpExecPhase::Executing, Some(8)),
        ImageStoppedStep::Done(None)
    ));
    assert!(matches!(
        select(OpExecPhase::FencingRollback, Some(8)),
        ImageStoppedStep::ReadTarget
    ));
    assert!(matches!(
        select(OpExecPhase::FencingRollback, Some(7)),
        ImageStoppedStep::ReadOriginal
    ));
    assert!(matches!(
        image_stopped_read::<u8>(ImageStoppedRead::Source {
            observed: None,
            rollback: true
        }),
        ImageStoppedStep::ReadParked
    ));
    assert!(matches!(
        image_stopped_read::<u8>(ImageStoppedRead::Source {
            observed: None,
            rollback: false
        }),
        ImageStoppedStep::Done(None)
    ));
    assert!(matches!(
        image_stopped_read(ImageStoppedRead::Parked(Some(7))),
        ImageStoppedStep::ReadAdmission(7)
    ));
    assert!(matches!(
        image_stopped_read(ImageStoppedRead::Retained {
            observed: 7,
            admission_matches: false
        }),
        ImageStoppedStep::Done(None)
    ));
    assert!(matches!(
        image_stopped_read(ImageStoppedRead::Retained {
            observed: 7,
            admission_matches: true
        }),
        ImageStoppedStep::Done(Some(7))
    ));
    let provider = ImageStoppedIdentity {
        uid: "uid",
        home: "home",
        generation: 8,
        image: "image",
        version: "version",
    };
    assert!(image_stopped_identity(
        Some("uid"),
        Some("home"),
        8,
        Some("image"),
        &provider
    ));
    assert!(!image_stopped_identity(
        Some("uid"),
        Some("home"),
        9,
        Some("image"),
        &provider
    ));
    assert!(!image_stopped_identity(
        Some("uid"),
        Some("home"),
        8,
        None,
        &provider
    ));
    assert!(!image_stopped_identity(
        Some("uid"),
        None,
        8,
        Some("image"),
        &provider
    ));
    assert!(!image_stopped_identity(
        None,
        Some("home"),
        8,
        Some("image"),
        &provider
    ));
    let missing_version = ImageStoppedIdentity {
        version: "",
        ..provider
    };
    assert!(!image_stopped_identity(
        Some("uid"),
        Some("home"),
        8,
        Some("image"),
        &missing_version
    ));
    assert!(image_physical_stop::<()>(Ok(())));
    assert!(!image_physical_stop(Err("unavailable")));
    assert!(image_rollback_authority(
        true,
        "operation",
        9,
        8,
        "operation",
        9,
        8
    ));
    assert!(!image_rollback_authority(
        true,
        "operation",
        9,
        8,
        "operation",
        8,
        8
    ));
    assert!(!image_rollback_authority(
        true,
        "operation",
        9,
        8,
        "other",
        9,
        8
    ));
    assert!(!image_rollback_authority(
        true,
        "operation",
        9,
        8,
        "operation",
        9,
        7
    ));
    assert!(!image_rollback_authority(
        false,
        "operation",
        9,
        8,
        "operation",
        9,
        8
    ));
}

#[test]
fn reopen_checks_credential_lease_and_dispatch_in_order() {
    assert_eq!(
        image_reopen_authority::<_, u8>(Some(7), None, ImageReopenAttempt::Rollback(81)),
        Some((7, 81))
    );
    assert_eq!(
        image_reopen_authority::<_, u8>(Some(7), None, ImageReopenAttempt::Target(88)),
        Some((7, 88))
    );
    assert_eq!(
        image_reopen_authority(Some(7), Some(9), ImageReopenAttempt::Target(88)),
        None
    );
    assert_eq!(
        image_reopen_authority::<_, u8>(Some(7), None, ImageReopenAttempt::Revive),
        None
    );
    let authority = ImageCredentialAuthority {
        generation: 7,
        provider_key_id: "key",
        provider_state_version: 9,
        issued_at: "issued",
        expires_at: "expiry",
        grant_fingerprint: "grant",
    };
    let source = ImageCredentialSource::Managed;
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Identity {
            sandbox: ("sandbox", "sandbox"),
            owner: ("owner", "different"),
            source: (source, source),
            authority: (authority, authority),
        }),
        ImageReopenMaterialStep::Done(false)
    ));
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Identity {
            sandbox: ("sandbox", "sandbox"),
            owner: ("owner", "owner"),
            source: (source, source),
            authority: (authority, authority),
        }),
        ImageReopenMaterialStep::CheckSource
    ));
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Source(false)),
        ImageReopenMaterialStep::Done(false)
    ));
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Source(true)),
        ImageReopenMaterialStep::CheckConnection
    ));
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Connection(true)),
        ImageReopenMaterialStep::Done(true)
    ));
    assert!(matches!(
        image_reopen_material(ImageReopenMaterialRead::Connection(false)),
        ImageReopenMaterialStep::Done(false)
    ));
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::UpdateSandboxImage,
        "worker".into(),
        0,
    )
    .unwrap();
    let deadline = lease.lease_until_ms;
    let mut displaced = lease.clone();
    displaced.owner_member = "different-worker".into();
    assert!(image_reopen_lease(Some(&lease), &lease, deadline - 1));
    assert!(!image_reopen_lease(Some(&displaced), &lease, deadline - 1));
    assert!(!image_reopen_lease(Some(&lease), &lease, deadline));
    assert!(!image_reopen_lease(None, &lease, deadline));
    assert!(image_reopen_dispatch(Confirmed::Applied(())));
    assert!(image_reopen_dispatch(Confirmed::Replayed(())));
    assert!(!image_reopen_dispatch(Confirmed::StaleFence));
    assert!(!image_reopen_dispatch(Confirmed::Superseded));
}

#[test]
fn receipt_matches_the_complete_normalized_context() {
    let receipt = OperationContext {
        sandbox_id: cma_types::SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "operation".into(),
            MajorOpKind::UpdateSandboxImage,
            "owner".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 2,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: Some(ProviderObjectVersion {
                uid: "claim".into(),
                resource_version: "version".into(),
            }),
            controller: None,
        },
    };
    assert!(image_reopen_context(&receipt, &receipt));
    let mut changed = receipt.clone();
    changed.attempt += 1;
    assert!(!image_reopen_context(&receipt, &changed));
    changed = receipt.clone();
    changed.lease.lease_until_ms += 1;
    assert!(!image_reopen_context(&receipt, &changed));
    changed = receipt.clone();
    changed.owner_epoch += 1;
    assert!(!image_reopen_context(&receipt, &changed));
    let mut raw_lease = serde_json::to_value(&receipt.lease).unwrap();
    raw_lease["admitted_fence"] = receipt.lease.op_fence.into();
    changed = receipt.clone();
    changed.lease = serde_json::from_value(raw_lease).unwrap();
    assert_eq!(
        changed.lease.originating_fence(),
        receipt.lease.originating_fence()
    );
    assert!(!image_reopen_context(&receipt, &changed));
    changed = receipt.clone();
    let QuiescenceTarget::Allocation {
        claim: Some(claim), ..
    } = &mut changed.quiescence_target
    else {
        panic!("expected allocation claim")
    };
    claim.resource_version = "different".into();
    assert!(!image_reopen_context(&receipt, &changed));
}

#[test]
fn credential_source_and_optional_authority_compare_every_coordinate() {
    use ImageCredentialSource::{Binding, Managed, ManagedConnection, Provided};

    let sources = [
        Managed,
        ManagedConnection {
            service: "github",
            connection: "current",
            repository: "one",
            private_read: false,
        },
        ManagedConnection {
            service: "other",
            connection: "current",
            repository: "one",
            private_read: false,
        },
        ManagedConnection {
            service: "github",
            connection: "other",
            repository: "one",
            private_read: false,
        },
        ManagedConnection {
            service: "github",
            connection: "current",
            repository: "two",
            private_read: false,
        },
        ManagedConnection {
            service: "github",
            connection: "current",
            repository: "one",
            private_read: true,
        },
        Provided {
            digest: "digest-one",
        },
        Provided {
            digest: "digest-two",
        },
        Binding {
            id: "binding",
            endpoint: None,
        },
        Binding {
            id: "binding",
            endpoint: Some(""),
        },
        Binding {
            id: "binding",
            endpoint: Some("endpoint"),
        },
        Binding {
            id: "other",
            endpoint: None,
        },
    ];
    for (i, left) in sources.iter().copied().enumerate() {
        for (j, right) in sources.iter().copied().enumerate() {
            assert_eq!(
                image_credential_source_matches(left, right),
                i == j,
                "{i}, {j}"
            );
        }
    }

    let authority = ImageCredentialAuthority {
        generation: 3,
        provider_key_id: "first",
        provider_state_version: 4,
        issued_at: "issued",
        expires_at: "expires",
        grant_fingerprint: "grant",
    };
    let authorities = [
        None,
        Some(authority),
        Some(ImageCredentialAuthority {
            generation: 4,
            ..authority
        }),
        Some(ImageCredentialAuthority {
            provider_key_id: "other",
            ..authority
        }),
        Some(ImageCredentialAuthority {
            provider_state_version: 5,
            ..authority
        }),
        Some(ImageCredentialAuthority {
            issued_at: "later",
            ..authority
        }),
        Some(ImageCredentialAuthority {
            expires_at: "earlier",
            ..authority
        }),
        Some(ImageCredentialAuthority {
            grant_fingerprint: "another",
            ..authority
        }),
    ];
    for (i, left) in authorities.iter().copied().enumerate() {
        for (j, right) in authorities.iter().copied().enumerate() {
            assert_eq!(
                image_optional_credential_authority_matches(left, right),
                i == j,
                "{i}, {j}"
            );
        }
    }
}
