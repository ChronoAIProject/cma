use cma_sandbox_domain::lease::{
    MajorOpKind::{ReviveSandbox, UpdateSandboxImage},
    OpExecPhase::{Executing, FencingRollback},
};
use cma_sandbox_ops::worker::lifecycle::{
    image_update_admission::{
        image_boot_leg, image_update_leg_admitted,
        ImageUpdateLeg::{Rollback, Target},
        ImageUpdateRefusal::{CustodyLost, Fatal, RetryAfterSeconds},
    },
    image_update_refusal::{
        observe_image_update_provider_refusal, observe_image_update_store_refusal,
        observe_nonexecuting_suspend_refusal,
    },
};
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

#[test]
fn target_readback_preserves_every_admitted_field() {
    use cma_sandbox_ops::{
        rules::RuntimeBindingEvidence,
        worker::lifecycle::image_update_admission::{
            image_target_readback_matches, ImageTargetReadback,
        },
    };

    let original = RuntimeBindingEvidence {
        boot: Some("boot"),
        handle: "runtime",
        version: "original",
        generation: Some(6),
        bound_at: "bound",
    };
    let admitted = ImageTargetReadback {
        request_id: "request",
        operation_id: "update",
        origin_fence: 19,
        image: "target",
        original,
        generation: 7,
    };
    assert!(image_target_readback_matches(admitted, admitted));
    for changed in [
        ImageTargetReadback {
            request_id: "other",
            ..admitted
        },
        ImageTargetReadback {
            operation_id: "other",
            ..admitted
        },
        ImageTargetReadback {
            origin_fence: 20,
            ..admitted
        },
        ImageTargetReadback {
            image: "other",
            ..admitted
        },
        ImageTargetReadback {
            generation: 8,
            ..admitted
        },
    ] {
        assert!(!image_target_readback_matches(admitted, changed));
    }
    for binding in [
        RuntimeBindingEvidence {
            boot: None,
            ..original
        },
        RuntimeBindingEvidence {
            boot: Some("other"),
            ..original
        },
        RuntimeBindingEvidence {
            handle: "other",
            ..original
        },
        RuntimeBindingEvidence {
            version: "other",
            ..original
        },
        RuntimeBindingEvidence {
            generation: None,
            ..original
        },
        RuntimeBindingEvidence {
            generation: Some(5),
            ..original
        },
        RuntimeBindingEvidence {
            bound_at: "other",
            ..original
        },
    ] {
        assert!(!image_target_readback_matches(
            admitted,
            ImageTargetReadback {
                original: binding,
                ..admitted
            },
        ));
    }
    let historical = ImageTargetReadback {
        original: RuntimeBindingEvidence {
            boot: None,
            generation: None,
            ..original
        },
        ..admitted
    };
    assert!(image_target_readback_matches(historical, historical));
    assert!(!image_target_readback_matches(historical, admitted));
}

#[test]
fn image_update_requires_the_right_leg_and_operation() {
    assert!(image_update_leg_admitted(
        UpdateSandboxImage,
        Executing,
        Target
    ));
    assert!(image_update_leg_admitted(
        UpdateSandboxImage,
        FencingRollback,
        Rollback
    ));
    assert!(!image_update_leg_admitted(
        UpdateSandboxImage,
        Executing,
        Rollback
    ));
    assert!(!image_update_leg_admitted(
        UpdateSandboxImage,
        FencingRollback,
        Target
    ));
    assert!(!image_update_leg_admitted(ReviveSandbox, Executing, Target));
    assert!(!image_update_leg_admitted(
        ReviveSandbox,
        FencingRollback,
        Rollback
    ));
}

#[test]
fn boot_selects_the_numbered_image_leg() {
    assert_eq!(image_boot_leg(UpdateSandboxImage, Executing), Some(Target));
    assert_eq!(
        image_boot_leg(UpdateSandboxImage, FencingRollback),
        Some(Rollback)
    );
    assert_eq!(image_boot_leg(ReviveSandbox, Executing), None);
    assert_eq!(image_boot_leg(ReviveSandbox, FencingRollback), None);
}

#[test]
fn launch_permit_requires_exact_live_or_present_replay() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::{
        image_launch_permit_current, ImageLaunchPermit,
        ImageLaunchPermitRead::{Live, Replay},
        ImagePermitPredecessor,
    };

    let predecessor = ImagePermitPredecessor {
        uid: "provider",
        revision: "7",
        digest: "original request",
        home: "persistent home",
        image: "original image",
        generation: 6,
        journal_recovery: false,
    };
    let permit = ImageLaunchPermit {
        runtime: "runtime",
        generation: 7,
        uid: "provider",
        revision: "7",
        operation: "update",
        resume: true,
        predecessor: Some(predecessor),
    };
    assert!(image_launch_permit_current(
        Some(permit),
        Live(Some(permit))
    ));
    assert!(image_launch_permit_current(
        Some(permit),
        Replay(Some(permit))
    ));
    assert!(image_launch_permit_current(None, Replay(None)));
    assert!(!image_launch_permit_current(Some(permit), Live(None)));
    assert!(!image_launch_permit_current(None, Replay(Some(permit))));
    for changed in [
        ImageLaunchPermit {
            revision: "8",
            ..permit
        },
        ImageLaunchPermit {
            resume: false,
            ..permit
        },
        ImageLaunchPermit {
            predecessor: None,
            ..permit
        },
        ImageLaunchPermit {
            predecessor: Some(ImagePermitPredecessor {
                digest: "other request",
                ..predecessor
            }),
            ..permit
        },
        ImageLaunchPermit {
            predecessor: Some(ImagePermitPredecessor {
                journal_recovery: true,
                ..predecessor
            }),
            ..permit
        },
    ] {
        assert!(!image_launch_permit_current(
            Some(permit),
            Live(Some(changed))
        ));
        assert!(!image_launch_permit_current(
            Some(permit),
            Replay(Some(changed))
        ));
    }
}

#[test]
fn image_update_refusal_preserves_custody_and_retry_delay() {
    for (error, outcome) in [
        (SandboxStoreError::Conflict, CustodyLost),
        (SandboxStoreError::NotFound, CustodyLost),
        (
            SandboxStoreError::Unavailable("store pending".into()),
            RetryAfterSeconds(1),
        ),
        (SandboxStoreError::SequenceConflict, Fatal),
    ] {
        assert_eq!(observe_image_update_store_refusal(&error), outcome);
    }

    for (error, outcome) in [
        (AdapterError::StaleFence { current_fence: 9 }, CustodyLost),
        (
            AdapterError::Unavailable("provider pending".into()),
            RetryAfterSeconds(1),
        ),
        (AdapterError::Rejected("provider refused".into()), Fatal),
    ] {
        assert_eq!(observe_image_update_provider_refusal(&error), outcome);
    }
}

#[test]
fn nonexecuting_suspend_retries_except_on_a_stale_fence() {
    assert_eq!(
        observe_nonexecuting_suspend_refusal(&AdapterError::StaleFence { current_fence: 9 }),
        CustodyLost
    );
    for error in [
        AdapterError::Unavailable("provider pending".into()),
        AdapterError::Rejected("provider refused".into()),
    ] {
        assert_eq!(
            observe_nonexecuting_suspend_refusal(&error),
            RetryAfterSeconds(1)
        );
    }
}

#[test]
fn permit_preparation_replays_only_admitted_spec_drift() {
    use cma_sandbox_ops::worker::lifecycle::{
        image_update_admission::ImagePermitPreparation,
        image_update_refusal::observe_image_permit_preparation,
    };

    for prior in [Some("stored permit"), None] {
        assert_eq!(
            observe_image_permit_preparation(Ok("transition"), prior).unwrap(),
            ImagePermitPreparation::Prepared("transition", prior)
        );
        let drift = observe_image_permit_preparation::<&str, _>(
            Err(AdapterError::AdmittedSandboxSpecDrift),
            prior,
        );
        match prior {
            Some(permit) => assert_eq!(drift.unwrap(), ImagePermitPreparation::Replay(permit)),
            None => assert!(matches!(
                drift.as_ref().map_err(Box::as_ref),
                Err(AdapterError::AdmittedSandboxSpecDrift)
            )),
        }
        assert!(matches!(
            observe_image_permit_preparation::<&str, _>(
                Err(AdapterError::StaleFence { current_fence: 19 }),
                prior,
            )
            .as_ref()
            .map_err(Box::as_ref),
            Err(AdapterError::StaleFence { current_fence: 19 })
        ));
    }
}

#[tokio::test]
async fn suspension_replay_requires_a_stored_permit_and_confirmed_stop() {
    use cma_sandbox_ops::worker::lifecycle::image_update_refusal::confirm_image_suspend_replay;
    use std::cell::Cell;

    for (permit, stopped, expected) in [
        (false, true, false),
        (false, false, false),
        (true, true, true),
        (true, false, false),
    ] {
        let polls = Cell::new(0);
        let retained_permit = permit.then_some(&71u64);
        let confirmed = confirm_image_suspend_replay(retained_permit, async {
            polls.set(polls.get() + 1);
            if stopped {
                Ok(())
            } else {
                Err(AdapterError::Unavailable("stop not confirmed".into()))
            }
        })
        .await;
        assert_eq!(confirmed, expected);
        assert_eq!(polls.get(), if permit { 1 } else { 0 });
    }
}

#[test]
fn confirmation_preserves_exact_values_and_absence() {
    use cma_operation_runner::fenced_timeout::Confirmed::*;
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::image_update_confirmed;

    assert_eq!(
        image_update_confirmed(Applied(Some("permit-a"))),
        Some(Some("permit-a"))
    );
    assert_eq!(
        image_update_confirmed(Replayed(Some("permit-b"))),
        Some(Some("permit-b"))
    );
    assert_eq!(image_update_confirmed(Replayed(None::<&str>)), Some(None));
    assert_eq!(image_update_confirmed::<u8>(StaleFence), None);
    assert_eq!(image_update_confirmed::<u8>(Superseded), None);
}

#[test]
fn rollback_finality_requires_the_admitted_allocation_identity() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::{
        image_rollback_finality_current, ImageRollbackIdentity,
    };

    let admitted = ImageRollbackIdentity {
        operation_id: "image-update",
        origin_fence: 11,
        target_generation: 22,
    };
    assert!(image_rollback_finality_current(true, admitted, admitted));
    assert!(!image_rollback_finality_current(false, admitted, admitted));
    for finality in [
        ImageRollbackIdentity {
            operation_id: "image-update-extra",
            ..admitted
        },
        ImageRollbackIdentity {
            origin_fence: 12,
            ..admitted
        },
        ImageRollbackIdentity {
            target_generation: 23,
            ..admitted
        },
    ] {
        assert!(!image_rollback_finality_current(true, admitted, finality));
    }
}

#[test]
fn resume_scope_requires_generation_image_and_home() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::image_resume_scope_matches;

    for (generation, image, home, expected) in [
        (7, Some("image-a"), Some("home-a"), true),
        (6, Some("image-a"), Some("home-a"), false),
        (8, Some("image-a"), Some("home-a"), false),
        (7, Some("image-b"), Some("home-a"), false),
        (7, Some("image-a"), Some("home-b"), false),
        (7, None, Some("home-a"), false),
        (7, Some("image-a"), None, false),
    ] {
        assert_eq!(
            image_resume_scope_matches(generation, image, home, 7, "image-a", "home-a"),
            expected
        );
    }
}

#[test]
fn resume_transition_requires_the_original_provider_revision() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::image_resume_transition_matches;

    assert!(image_resume_transition_matches("pod-a", "7", "pod-a", "7"));
    assert!(!image_resume_transition_matches("pod-a", "7", "pod-a", "8"));
    assert!(!image_resume_transition_matches("pod-a", "7", "pod-b", "7"));
}

#[test]
fn anchor_source_preserves_the_selected_request() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::image_anchor_source;

    let original = String::from("runtime");
    let target = String::from("runtime");
    for (generation, expected) in [(7, &original), (6, &target), (8, &target)] {
        let source = image_anchor_source(generation, (7, &original), &target);
        assert!(std::ptr::eq(source, expected));
    }
}

#[test]
fn parked_probe_requires_missing_primary_and_keeps_original_binding() {
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::{
        image_parked_probe, ImageProbeBinding,
    };

    let parked = ImageProbeBinding {
        image: "retained-image",
        generation: 11,
    };
    let stopped = "verified-primary";
    assert_eq!(image_parked_probe::<&str>(None, Some(parked)), Some(parked));
    assert_eq!(image_parked_probe(Some(&stopped), Some(parked)), None);
    assert_eq!(image_parked_probe::<&str>(None, None), None);
}

#[test]
fn unlaunched_source_requires_the_exact_stopped_generation() {
    use cma_sandbox_domain::lease::OpExecPhase;
    use cma_sandbox_ops::worker::lifecycle::image_update_admission::{
        image_unlaunched_source, ImageProbeBinding, ImageStoppedRollback, ImageUnlaunchedSource,
    };

    let rollback = Some(ImageStoppedRollback {
        suspended_generation: 7,
        parked_generation: 11,
    });
    let exact = ImageProbeBinding {
        image: "updated",
        generation: 7,
    };
    assert_eq!(
        image_unlaunched_source(OpExecPhase::Executing, exact, "original", rollback),
        None
    );
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        assert_eq!(
            image_unlaunched_source(phase, exact, "original", None),
            Some(ImageUnlaunchedSource {
                primary_override: None,
                parked_fallback: None,
            })
        );
    }
    for generation in [6, 7, 8] {
        let target = ImageProbeBinding {
            generation,
            ..exact
        };
        assert_eq!(
            image_unlaunched_source(OpExecPhase::FencingRollback, target, "original", rollback),
            Some(ImageUnlaunchedSource {
                primary_override: (generation == 7).then_some(exact),
                parked_fallback: Some(ImageProbeBinding {
                    image: "original",
                    generation: 11
                }),
            })
        );
    }
}
