use std::{
    future::{pending, ready},
    sync::Mutex,
    time::Duration,
};

use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_sandbox_ops::native_image_anchor::{
    recover_image_anchor, ImageAnchor, ImageAnchorEffects, ImageAnchorResult,
};
use layer2_core::sandbox::RuntimeBinding;
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxSpec,
};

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
