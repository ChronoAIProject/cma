use cma_sandbox_ops::worker::receiver_provider_replay::cold_rollback_evidence;

#[tokio::test]
async fn cold_rollback_reads_stop_at_the_first_evidence_or_store_error() {
    use std::cell::RefCell;

    for (answers, expected, reads) in [
        ([Ok(true), Ok(true), Ok(true)], Ok(true), &["journal"][..]),
        (
            [Ok(false), Ok(true), Ok(true)],
            Ok(true),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Ok(true)],
            Ok(true),
            &["journal", "detached", "guard"],
        ),
        (
            [Ok(false), Ok(false), Ok(false)],
            Ok(false),
            &["journal", "detached", "guard"],
        ),
        (
            [Err("journal"), Ok(true), Ok(true)],
            Err("journal"),
            &["journal"],
        ),
        (
            [Ok(false), Err("detached"), Ok(true)],
            Err("detached"),
            &["journal", "detached"],
        ),
        (
            [Ok(false), Ok(false), Err("guard")],
            Err("guard"),
            &["journal", "detached", "guard"],
        ),
    ] {
        let observed = RefCell::new(Vec::new());
        let read = |source, answer| {
            let observed = &observed;
            async move {
                observed.borrow_mut().push(source);
                answer
            }
        };
        let result = cold_rollback_evidence(
            read("journal", answers[0]),
            read("detached", answers[1]),
            read("guard", answers[2]),
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(observed.into_inner().as_slice(), reads);
    }
}

#[tokio::test]
async fn image_replay_keeps_the_selected_effect_and_exact_committed_permit() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::receiver_provider_replay::read_image_replay;
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle::new("fixture-runtime"),
        generation: 3,
        controller_uid: "fixture-controller".into(),
        resource_version: "fixture-version".into(),
        operation_id: "fixture-operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    for (rollback, expected_key, observed) in [
        (
            false,
            "update.start_target",
            Confirmed::Applied(Some(permit.clone())),
        ),
        (
            true,
            "update.start_anchor",
            Confirmed::Replayed(Some(permit.clone())),
        ),
    ] {
        let (effect, retained) = read_image_replay(
            rollback,
            async { Ok::<_, ()>(observed.clone()) },
            async { Ok(true) },
            async { Ok(observed.clone()) },
            async { panic!("unexpected target fallback") },
        )
        .await
        .unwrap()
        .expect("expected the committed launch permit");
        assert_eq!(effect.key(), expected_key);
        assert_eq!(retained, permit);
    }
    for absent in [
        Confirmed::Applied(None),
        Confirmed::Replayed(None),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        let observed = read_image_replay::<RuntimeTransitionPermit, ()>(
            true,
            async { panic!("rollback must not read the forward permit") },
            async { Ok(true) },
            async { Ok(absent) },
            async { Ok(Confirmed::StaleFence) },
        )
        .await
        .unwrap();
        assert!(observed.is_none());
    }
}

#[tokio::test]
async fn image_replay_keeps_anchor_and_target_reads_in_order() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::worker::receiver_provider_replay::read_image_replay;
    use std::cell::RefCell;

    let scenarios = [
        (
            false,
            Ok(true),
            Ok(Confirmed::Applied(Some("anchor"))),
            Ok(Some("forward")),
            &["forward"][..],
        ),
        (
            true,
            Ok(false),
            Ok(Confirmed::Applied(Some("anchor"))),
            Ok(Some("target")),
            &["pin", "target"][..],
        ),
        (
            true,
            Ok(true),
            Ok(Confirmed::Replayed(Some("anchor"))),
            Ok(Some("anchor")),
            &["pin", "anchor"][..],
        ),
        (
            true,
            Ok(true),
            Ok(Confirmed::StaleFence),
            Ok(Some("target")),
            &["pin", "anchor", "target"][..],
        ),
        (
            true,
            Err("pin unavailable"),
            Ok(Confirmed::StaleFence),
            Err("pin unavailable"),
            &["pin"][..],
        ),
        (
            true,
            Ok(true),
            Err("anchor unavailable"),
            Err("anchor unavailable"),
            &["pin", "anchor"][..],
        ),
    ];
    for (rollback, pin, anchor, expected, reads) in scenarios {
        let observed = RefCell::new(Vec::new());
        let result = read_image_replay(
            rollback,
            async {
                observed.borrow_mut().push("forward");
                Ok(Confirmed::Applied(Some("forward")))
            },
            async {
                observed.borrow_mut().push("pin");
                pin
            },
            async {
                observed.borrow_mut().push("anchor");
                anchor
            },
            async {
                observed.borrow_mut().push("target");
                Ok(Confirmed::Replayed(Some("target")))
            },
        )
        .await;
        assert_eq!(
            result.map(|permit| permit.map(|(_, value)| value)),
            expected
        );
        assert_eq!(observed.into_inner().as_slice(), reads);
    }
}

#[tokio::test]
async fn provider_replay_polls_only_the_admitted_source() {
    use cma_sandbox_domain::lease::{MajorOpKind::*, OpExecPhase::*};
    use cma_sandbox_ops::worker::receiver_provider_replay::{read_provider_replay, ProviderReplay};
    use std::cell::RefCell;

    async fn read<T>(
        calls: &RefCell<Vec<&'static str>>,
        port: &'static str,
        result: Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        calls.borrow_mut().push(port);
        result
    }

    let cases = [
        (
            ProvisionSandbox,
            FencingRollback,
            Ok(true),
            Ok("create"),
            &["cold-rollback"][..],
        ),
        (
            ProvisionSandbox,
            FencingRollback,
            Ok(false),
            Ok("none"),
            &["cold-rollback"][..],
        ),
        (
            ProvisionSandbox,
            FencingRollback,
            Err("store failed"),
            Err("store failed"),
            &["cold-rollback"][..],
        ),
        (
            ClaimPreparedSandbox,
            FencingRollback,
            Ok(true),
            Ok("create"),
            &["prepared-rollback"][..],
        ),
        (
            ProvisionSandbox,
            Executing,
            Ok(true),
            Ok("allocation"),
            &["cold-allocation"][..],
        ),
        (
            PauseSandbox,
            Executing,
            Ok(true),
            Ok("pause permit"),
            &["pause"][..],
        ),
        (
            ReviveSandbox,
            FencingRollback,
            Ok(true),
            Ok("revive permit"),
            &["revive"][..],
        ),
        (
            UpdateSandboxImage,
            Executing,
            Ok(true),
            Ok("image target"),
            &["image-forward"][..],
        ),
        (
            UpdateSandboxImage,
            FencingRollback,
            Ok(true),
            Ok("image anchor"),
            &["image-rollback"][..],
        ),
        (
            ClaimPreparedSandbox,
            Executing,
            Ok(true),
            Ok("none"),
            &[][..],
        ),
        (StopAgent, Executing, Ok(true), Ok("none"), &[][..]),
    ];
    for (operation, phase, journal, expected, ports) in cases {
        use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;

        let calls = RefCell::new(Vec::new());
        let replay = read_provider_replay(
            (operation, phase),
            read(&calls, "cold-rollback", journal),
            read(&calls, "prepared-rollback", Ok(true)),
            read(&calls, "cold-allocation", Ok(true)),
            read(&calls, "pause", Ok(Some("pause permit"))),
            read(&calls, "revive", Ok(Some("revive permit"))),
            |rollback| {
                if rollback {
                    read(
                        &calls,
                        "image-rollback",
                        Ok(Some((ImageUpdateEffect::StartAnchor, "image anchor"))),
                    )
                } else {
                    read(
                        &calls,
                        "image-forward",
                        Ok(Some((ImageUpdateEffect::StartTarget, "image target"))),
                    )
                }
            },
        )
        .await;
        let actual = replay.map(|replay| match replay {
            Some(ProviderReplay::ColdAllocation) => "allocation",
            Some(ProviderReplay::CreateRollback) => "create",
            Some(ProviderReplay::Pause(permit) | ProviderReplay::Revive(permit)) => permit,
            Some(ProviderReplay::ImageUpdate(effect, "image target")) => {
                assert_eq!(effect.key(), "update.start_target");
                "image target"
            }
            Some(ProviderReplay::ImageUpdate(effect, "image anchor")) => {
                assert_eq!(effect.key(), "update.start_anchor");
                "image anchor"
            }
            Some(ProviderReplay::ImageUpdate(_, permit)) => panic!("unexpected permit: {permit}"),
            None => "none",
        });
        assert_eq!(actual, expected);
        assert_eq!(calls.into_inner().as_slice(), ports);
    }
}

#[test]
fn replay_access_keeps_the_exact_permit_and_effect() {
    use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect::*;
    use cma_sandbox_ops::worker::{
        receiver_provider_replay::ProviderReplay,
        receiver_replay_access::{image_replay_permit, pause_replay_permit, revive_replay_permit},
    };
    let pause = ProviderReplay::<u64, u64>::Pause(19);
    let revive = ProviderReplay::<u64, u64>::Revive(23);
    assert_eq!(pause_replay_permit(&pause), Some(&19));
    assert!(pause_replay_permit(&revive).is_none());
    assert_eq!(revive_replay_permit(&revive), Some(&23));
    assert!(revive_replay_permit(&pause).is_none());
    assert!(image_replay_permit(&pause, StartTarget).is_none());
    let effects = [
        SuspendOriginal,
        SuspendRollbackSource,
        StartTarget,
        SuspendTarget,
        StartAnchor,
        SuspendAnchor,
    ];
    for (selected, effect) in effects.into_iter().enumerate() {
        let stored = ProviderReplay::<u64, u64>::ImageUpdate(effect, 29);
        assert!(pause_replay_permit(&stored).is_none());
        assert!(revive_replay_permit(&stored).is_none());
        for (requested, key) in effects.into_iter().enumerate() {
            assert_eq!(
                image_replay_permit(&stored, key),
                (selected == requested).then_some(&29),
            );
        }
    }
}
