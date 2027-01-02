use cma_operation_runner::workspace::displacement::{
    NativeWorkspacePin, WorkspaceCapturedPod, WorkspaceRuntimePin,
};
use cma_operation_runner::workspace::native_pin::*;

#[test]
fn native_capture_requires_both_an_initialization_and_native_member() {
    assert!(native_capture_required(true, Some("member")));
    assert!(native_capture_required(true, Some("")));
    assert!(!native_capture_required(true, None));
    assert!(!native_capture_required(false, Some("member")));
    assert!(!native_capture_required(false, None));
}

#[test]
fn native_capture_preserves_the_complete_saved_pod() {
    use NativeWorkspacePin::*;
    let runtime = WorkspaceRuntimePin {
        sandbox_id: "sandbox",
        runtime_id: "runtime",
        generation: 2,
        boot_id: "boot",
        home_identity: "home",
    };
    let pod = WorkspaceCapturedPod {
        operation: "operation",
        runtime,
        member_uid: "member",
        pod_uid: "pod",
        request_digest: "digest",
    };
    let fresh = NativePinObservation {
        pod,
        matches_target: true,
    };
    assert_eq!(
        select_native_workspace_pin(None, None, Some(fresh)),
        SaveCapture
    );
    assert_eq!(
        select_native_workspace_pin(Some(true), None, Some(fresh)),
        SaveCapture
    );
    assert_eq!(
        select_native_workspace_pin(Some(true), Some(pod), None),
        ReuseCapture
    );
    assert_eq!(
        select_native_workspace_pin(Some(true), Some(pod), Some(fresh)),
        ReuseCapture
    );
    assert_eq!(
        select_native_workspace_pin(Some(false), None, None),
        WaitForCapture
    );
    assert_eq!(
        select_native_workspace_pin(None, Some(pod), Some(fresh)),
        Refuse
    );
    assert_eq!(
        select_native_workspace_pin(Some(false), None, Some(fresh)),
        Refuse
    );
    assert_eq!(
        select_native_workspace_pin(
            Some(true),
            Some(pod),
            Some(NativePinObservation {
                matches_target: false,
                ..fresh
            })
        ),
        Refuse
    );
    for changed_runtime in [
        WorkspaceRuntimePin {
            sandbox_id: "other",
            ..runtime
        },
        WorkspaceRuntimePin {
            runtime_id: "other",
            ..runtime
        },
        WorkspaceRuntimePin {
            generation: 3,
            ..runtime
        },
        WorkspaceRuntimePin {
            boot_id: "other",
            ..runtime
        },
        WorkspaceRuntimePin {
            home_identity: "other",
            ..runtime
        },
    ] {
        let changed = WorkspaceCapturedPod {
            runtime: changed_runtime,
            ..pod
        };
        assert_eq!(
            select_native_workspace_pin(
                Some(true),
                Some(pod),
                Some(NativePinObservation {
                    pod: changed,
                    ..fresh
                })
            ),
            Refuse
        );
    }
    for changed in [
        WorkspaceCapturedPod {
            operation: "other",
            ..pod
        },
        WorkspaceCapturedPod {
            member_uid: "other",
            ..pod
        },
        WorkspaceCapturedPod {
            pod_uid: "other",
            ..pod
        },
        WorkspaceCapturedPod {
            request_digest: "other",
            ..pod
        },
    ] {
        assert_eq!(
            select_native_workspace_pin(
                Some(true),
                Some(pod),
                Some(NativePinObservation {
                    pod: changed,
                    ..fresh
                })
            ),
            Refuse
        );
    }
}
