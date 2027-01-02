use cma_operation_runner::workspace::displacement::{NativeWorkspacePin, WorkspaceCapturedPod};
use cma_operation_runner::workspace::native_pin::*;
use vstd::prelude::*;

verus! {

pub fn check_native_capture_required(member: &str) {
    let native_send = native_capture_required(true, Some(member));
    let managed_send = native_capture_required(true, None);
    let native_pin_only = native_capture_required(false, Some(member));
    assert(native_send && !managed_send && !native_pin_only); // checks native_capture_required_result with workspace_native_pin_client::check_native_capture_required in workspace_native_pin::native_capture_requires_both_an_initialization_and_native_member
}

pub fn check_select_native_workspace_pin(stored: WorkspaceCapturedPod<'_>, foreign_uid: &str)
    requires stored.pod_uid@ != foreign_uid@,
{
    let same = NativePinObservation { pod: stored, matches_target: true };
    let changed = NativePinObservation {
        pod: WorkspaceCapturedPod { pod_uid: foreign_uid, ..stored },
        matches_target: true,
    };
    let fresh = select_native_workspace_pin(None, None, Some(same));
    let absent = select_native_workspace_pin(Some(true), Some(stored), None);
    let exact = select_native_workspace_pin(Some(true), Some(stored), Some(same));
    let changed = select_native_workspace_pin(Some(true), Some(stored), Some(changed));
    let unqualified = select_native_workspace_pin(Some(true), Some(stored), Some(NativePinObservation {
        matches_target: false, ..same
    }));
    assert(fresh is SaveCapture && absent is ReuseCapture && exact is ReuseCapture && changed is Refuse && unqualified is Refuse); // checks select_native_workspace_pin_result with workspace_native_pin_client::check_select_native_workspace_pin in workspace_native_pin::native_capture_preserves_the_complete_saved_pod
    let no_capture = select_native_workspace_pin(Some(false), None, None);
    let other_target = select_native_workspace_pin(Some(false), None, Some(same));
    assert(no_capture is WaitForCapture && other_target is Refuse);
}

}
