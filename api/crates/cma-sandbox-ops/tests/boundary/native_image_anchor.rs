use std::{
    future::{pending, ready},
    sync::Mutex,
    time::Duration,
};

use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::native_image_anchor::{
    admit_image_rollback, recover_image_anchor, ImageAnchor, ImageAnchorEffects, ImageAnchorResult,
};
use cma_sandbox_ops::worker::lifecycle::image_stopped_source::StoppedImageTarget;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxHomeRecovery, SandboxRotationIdentity, SandboxStatus, SandboxStoreError,
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxSpec,
};

#[tokio::test]
async fn rollback_admission_checks_the_lease_before_reading_the_target() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let binding = sandbox.runtime.as_ref().unwrap().clone();
    let mut context = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: serde_json::from_value(serde_json::json!({
            "op_id": "update-image", "op_kind": "update_sandbox_image", "op_fence": 7,
            "owner_member": "member", "lease_until_ms": 100, "deadline_at_ms": 150,
            "phase": "fencing_rollback",
        }))
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "retained-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let view: fn(&RuntimeBinding) -> StoppedImageTarget<'_> = |binding| StoppedImageTarget {
        request_id: "image-request",
        operation_id: "update-image",
        origin_fence: 7,
        image: "next-image",
        original: binding,
        generation: 2,
    };

    context.lease.phase = OpExecPhase::Executing;
    let refused = admit_image_rollback(
        &context,
        "fixture",
        async { panic!("unexpected target read") },
        view,
    )
    .await;
    assert!(matches!(refused, Err(PhaseBError::CustodyLost)));
    context.lease.phase = OpExecPhase::FencingRollback;
    context.lease.op_kind = MajorOpKind::ReviveSandbox;
    let refused = admit_image_rollback(
        &context,
        "fixture",
        async { panic!("unexpected target read") },
        view,
    )
    .await;
    assert!(matches!(refused, Err(PhaseBError::CustodyLost)));
    context.lease.op_kind = MajorOpKind::UpdateSandboxImage;

    let missing = admit_image_rollback(&context, "fixture", ready(Ok(None)), view).await;
    assert!(matches!(missing, Err(PhaseBError::CustodyLost)));
    let offline = admit_image_rollback(
        &context,
        "fixture",
        ready(Err(SandboxStoreError::Unavailable("target read".into()))),
        view,
    )
    .await;
    assert!(
        matches!(offline, Err(PhaseBError::RetryAfter(delay)) if delay == Duration::from_secs(1))
    );
    let allowed = admit_image_rollback(
        &context,
        "fixture",
        ready(Ok(Some((sandbox.clone(), binding.clone())))),
        view,
    )
    .await
    .unwrap();
    assert_eq!(allowed.sandbox, sandbox);
    assert_eq!(allowed.target, binding);
    assert_eq!(allowed.original.generation, 1);
    assert_eq!(allowed.original.expected_image.as_deref(), Some("image-v1"));
    assert_eq!(allowed.successor.generation, 2);
    assert_eq!(allowed.successor.handle, allowed.original.handle);
    assert_eq!(
        allowed.successor.expected_image.as_deref(),
        Some("next-image")
    );

    let mut rotating = sandbox;
    rotating.status = SandboxStatus::Rotating;
    rotating.hydrate_operation_lease(Some(context.lease.clone()));
    rotating.lifecycle.suspended_runtime = rotating.runtime.take().map(Box::new);
    rotating.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: status.home_identity.clone(),
        source_generation: 1,
        resume_pause: None,
    }));
    let plan = serde_json::json!({"fixture": true});
    let recovery = SandboxUnpublishedRecoveryState {
        operation_id: context.lease.op_id.clone(),
        admitted_at: rotating.updated_at.clone(),
        identity: SandboxRotationIdentity::capture(&rotating, &[]).unwrap(),
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: rotating.id.clone(),
            runtime_id: binding.runtime_id.clone(),
            runtime_generation: 1,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: status.home_identity,
            boot_id: binding.boot_id.clone(),
            runtime_process_absent: false,
            requires_native_quiescence: true,
            provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan)
                .unwrap(),
            provider_plan: plan,
            conversations: vec![],
        }),
        quiescence: None,
    };
    recovery.validate_for(&rotating).unwrap();
    rotating.lifecycle.unpublished_recovery = Some(Box::new(recovery));
    let foreign = RuntimeBinding {
        bound_at: "foreign".into(),
        ..binding.clone()
    };
    let bad_binding = admit_image_rollback(
        &context,
        "fixture",
        ready(Ok(Some((rotating.clone(), foreign)))),
        view,
    )
    .await;
    assert!(matches!(bad_binding, Err(PhaseBError::Fatal)));
    let pending_quiescence = admit_image_rollback(
        &context,
        "fixture",
        ready(Ok(Some((rotating, binding)))),
        view,
    )
    .await;
    assert!(
        matches!(pending_quiescence, Err(PhaseBError::RetryAfter(delay)) if delay == Duration::from_secs(1))
    );
}

#[tokio::test(start_paused = true)]
async fn anchor_reopen_and_stop_keep_the_original_call_order() {
    #[derive(Clone, Copy)]
    enum Path {
        Reopened,
        CustodyLostDuringReopen,
        UnverifiedDuringReopen,
        RetryBeforeDeadline,
        RetryAfterDeadline,
        TimeoutAfterDeadline,
        AnchorStopped,
        KeepOriginal,
        Park,
        ParkLost,
        Suspend,
        StaleSource,
    }
    fn require_send<T: Send>(value: T) -> T {
        value
    }

    let binding = RuntimeBinding {
        boot_id: Some("original-boot".into()),
        runtime_id: "retained-runtime".into(),
        runtime_version: "original-image".into(),
        provision_generation: Some(1),
        bound_at: "2026-10-01T00:00:00Z".into(),
    };
    let original = RuntimeAdoptionRequest::new(
        1,
        RuntimeHandle::new("retained-runtime"),
        SandboxSpec {
            runtime_image: Some("original-image".into()),
            ..SandboxSpec::default()
        },
    )
    .with_expected_image("original-image");
    let target = RuntimeAdoptionRequest::new(
        2,
        RuntimeHandle::new("retained-runtime"),
        SandboxSpec {
            runtime_image: Some("target-image".into()),
            ..SandboxSpec::default()
        },
    )
    .with_expected_image("target-image");
    let stopped = ["clock", "close", "verify-anchor"];
    let source = ["clock", "close", "verify-anchor", "verify-source"];

    for (path, expected) in [
        (Path::Reopened, &["clock", "reopen"][..]),
        (Path::CustodyLostDuringReopen, &["clock", "reopen"]),
        (Path::UnverifiedDuringReopen, &["clock", "reopen"]),
        (Path::RetryBeforeDeadline, &["clock", "reopen", "clock"]),
        (
            Path::RetryAfterDeadline,
            &["clock", "reopen", "clock", "close", "verify-anchor"],
        ),
        (
            Path::TimeoutAfterDeadline,
            &["clock", "reopen", "clock", "close", "verify-anchor"],
        ),
        (Path::AnchorStopped, &stopped),
        (Path::KeepOriginal, &source),
        (
            Path::Park,
            &["clock", "close", "verify-anchor", "verify-source", "park"],
        ),
        (
            Path::ParkLost,
            &["clock", "close", "verify-anchor", "verify-source", "park"],
        ),
        (
            Path::Suspend,
            &[
                "clock",
                "close",
                "verify-anchor",
                "verify-source",
                "suspend",
            ],
        ),
        (Path::StaleSource, &source),
    ] {
        let calls = Mutex::new(Vec::new());
        let record = |call| calls.lock().unwrap().push(call);
        let source = if matches!(path, Path::KeepOriginal) {
            &original
        } else {
            &target
        };
        let check_anchor = |request: &RuntimeAdoptionRequest| {
            assert_eq!(request.generation, 3);
            assert_eq!(request.handle.as_str(), "retained-runtime");
            assert_eq!(
                request.spec.runtime_image.as_deref(),
                Some("original-image")
            );
            assert_eq!(request.expected_image.as_deref(), Some("original-image"));
        };
        let result = require_send(recover_image_anchor(
            ImageAnchor {
                original: &original,
                source,
                binding: &binding,
                generation: 3,
                deadline_ms: 150,
            },
            ImageAnchorEffects {
                clock: || {
                    let mut calls = calls.lock().unwrap();
                    let first = calls.is_empty();
                    calls.push("clock");
                    let now = match path {
                        Path::Reopened
                        | Path::CustodyLostDuringReopen
                        | Path::UnverifiedDuringReopen
                        | Path::RetryBeforeDeadline => 50,
                        Path::RetryAfterDeadline | Path::TimeoutAfterDeadline if first => 50,
                        _ => 150,
                    };
                    ready(Ok(now))
                },
                reopen: || async {
                    record("reopen");
                    match path {
                        Path::Reopened => Ok("verified receipt"),
                        Path::CustodyLostDuringReopen => Err(PhaseBError::CustodyLost),
                        Path::UnverifiedDuringReopen => Err(PhaseBError::RetainedRuntimeUnverified),
                        Path::TimeoutAfterDeadline => pending().await,
                        _ => Err(PhaseBError::RetryAfter(Duration::from_secs(1))),
                    }
                },
                close: || {
                    record("close");
                    ready(Ok(Some(RuntimeTransitionPermit {
                        runtime: original.handle.clone(),
                        generation: 3,
                        controller_uid: "controller".into(),
                        resource_version: "closed-version".into(),
                        operation_id: "start-anchor".into(),
                        action: RuntimeTransitionAction::Resume,
                    })))
                },
                verify: |request: RuntimeAdoptionRequest| {
                    if request.generation == 3 {
                        record("verify-anchor");
                        check_anchor(&request);
                        return ready(match path {
                            Path::AnchorStopped
                            | Path::RetryAfterDeadline
                            | Path::TimeoutAfterDeadline => Ok(()),
                            _ => Err(AdapterError::Unavailable("anchor still running".into())),
                        });
                    }
                    record("verify-source");
                    assert_eq!(request.generation, source.generation);
                    assert_eq!(request.expected_image, source.expected_image);
                    ready(match path {
                        Path::StaleSource => Err(AdapterError::StaleFence { current_fence: 9 }),
                        Path::Suspend => Err(AdapterError::Unavailable("source inspection".into())),
                        _ => Ok(()),
                    })
                },
                park: |request| {
                    record("park");
                    check_anchor(&request);
                    ready(Ok(matches!(path, Path::Park)))
                },
                suspend: |request| {
                    record("suspend");
                    check_anchor(&request);
                    ready(Ok(()))
                },
            },
        ))
        .await;
        assert_eq!(*calls.lock().unwrap(), expected);
        match path {
            Path::Reopened => assert!(matches!(
                result.unwrap(),
                Some(ImageAnchorResult::Reopened("verified receipt"))
            )),
            Path::CustodyLostDuringReopen | Path::RetryBeforeDeadline | Path::ParkLost => {
                assert!(result.unwrap().is_none());
            }
            Path::StaleSource => assert!(matches!(result, Err(PhaseBError::CustodyLost))),
            Path::UnverifiedDuringReopen => {
                assert!(matches!(
                    result,
                    Err(PhaseBError::RetainedRuntimeUnverified)
                ))
            }
            _ => {
                let Some(ImageAnchorResult::Paused(receipt)) = result.unwrap() else {
                    panic!("expected the stopped binding");
                };
                if matches!(path, Path::KeepOriginal) {
                    assert_eq!(receipt, binding);
                } else {
                    assert_eq!(receipt.provision_generation, Some(3));
                    assert!(receipt.boot_id.is_none());
                    assert_eq!(receipt.runtime_version, binding.runtime_version);
                    assert_eq!(receipt.runtime_id, binding.runtime_id);
                    assert_eq!(receipt.bound_at, binding.bound_at);
                }
            }
        }
    }
}

#[tokio::test]
async fn suspension_fallback_runs_only_after_failed_verification() {
    use cma_sandbox_ops::native_image_anchor::ensure_image_suspended;
    use std::cell::RefCell;

    let events = RefCell::new(Vec::new());
    for (verified, stopped, expected, calls) in [
        (Ok(()), Err(PhaseBError::Fatal), Ok(()), vec!["verify"]),
        (
            Err(AdapterError::Unavailable("verify".into())),
            Ok(()),
            Ok(()),
            vec!["verify", "suspend"],
        ),
        (
            Err(AdapterError::Rejected("foreign runtime".into())),
            Err(PhaseBError::CustodyLost),
            Err(PhaseBError::CustodyLost),
            vec!["verify", "suspend"],
        ),
    ] {
        let result = ensure_image_suspended(
            async {
                events.borrow_mut().push("verify");
                verified
            },
            async {
                events.borrow_mut().push("suspend");
                stopped
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(events.take(), calls);
    }
}

#[tokio::test]
async fn anchor_reservation_uses_only_the_confirmed_stopped_source() {
    use cma_operation_runner::fenced_timeout::{image_update::StoppedSource, Confirmed};
    use cma_sandbox_ops::native_image_anchor::reserve_image_anchor;
    use std::cell::RefCell;

    let original =
        RuntimeAdoptionRequest::new(7, RuntimeHandle::new("original"), SandboxSpec::default());
    let successor =
        RuntimeAdoptionRequest::new(9, RuntimeHandle::new("successor"), SandboxSpec::default());
    let permit = RuntimeTransitionPermit {
        runtime: successor.handle.clone(),
        generation: successor.generation,
        controller_uid: "controller".into(),
        resource_version: "41".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Resume,
    };

    for (read, expected) in [
        (Ok(Some("held")), Ok(Some("held"))),
        (
            Err(SandboxStoreError::Unavailable("read interrupted".into())),
            Err(PhaseBError::RetryAfter(Duration::from_secs(1))),
        ),
    ] {
        assert_eq!(
            reserve_image_anchor(
                &original,
                &successor,
                ready(read),
                async { panic!("must keep the original read result") },
                |_, _| async { panic!("must not reserve") },
            )
            .await,
            expected,
        );
    }

    let events = RefCell::new(Vec::new());
    for (observed, source, closed, confirmation, expected) in [
        (
            StoppedSource::Original { closed_launch: None },
            &original,
            None,
            Ok(Confirmed::Applied("applied")),
            Ok(Some("applied")),
        ),
        (
            StoppedSource::Original {
                closed_launch: Some(permit.clone()),
            },
            &original,
            Some(&permit),
            Ok(Confirmed::Replayed("replayed")),
            Ok(Some("replayed")),
        ),
        (
            StoppedSource::Target {
                closed_launch: permit.clone(),
            },
            &successor,
            Some(&permit),
            Ok(Confirmed::StaleFence),
            Ok(None),
        ),
        (
            StoppedSource::Target {
                closed_launch: permit.clone(),
            },
            &successor,
            Some(&permit),
            Ok(Confirmed::Superseded),
            Ok(None),
        ),
        (
            StoppedSource::Target {
                closed_launch: permit.clone(),
            },
            &successor,
            Some(&permit),
            Err(PhaseBError::Fatal),
            Err(PhaseBError::Fatal),
        ),
    ] {
        let result = reserve_image_anchor(
            &original,
            &successor,
            async {
                events.borrow_mut().push("read");
                Ok(None)
            },
            async {
                events.borrow_mut().push("stop");
                Ok(observed)
            },
            |selected, retained| {
                assert!(std::ptr::eq(selected, source));
                assert_eq!(retained.as_ref(), closed);
                events.borrow_mut().push("reserve");
                ready(confirmation)
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(events.take(), ["read", "stop", "reserve"]);
    }

    let result = reserve_image_anchor(
        &original,
        &successor,
        ready(Ok(None::<()>)),
        ready(Err(PhaseBError::RetainedRuntimeUnverified)),
        |_, _| async { panic!("a failed provider stop grants no write") },
    )
    .await;
    assert_eq!(result, Err(PhaseBError::RetainedRuntimeUnverified));
}
