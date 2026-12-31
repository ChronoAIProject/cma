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
