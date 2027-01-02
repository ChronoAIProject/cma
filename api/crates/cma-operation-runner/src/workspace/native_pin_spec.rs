verus! {

pub open spec fn native_capture_required_result(
    sends_initialization: bool, retained_member: Option<&str>, result: bool,
) -> bool {
    result <==> sends_initialization && retained_member is Some
}

pub open spec fn same_captured_pod(
    stored: WorkspaceCapturedPod<'_>, fresh: WorkspaceCapturedPod<'_>,
) -> bool {
    &&& (stored.operation@, stored.member_uid@, stored.pod_uid@, stored.request_digest@)
        == (fresh.operation@, fresh.member_uid@, fresh.pod_uid@, fresh.request_digest@)
    &&& (stored.runtime.sandbox_id@, stored.runtime.runtime_id@, stored.runtime.generation,
        stored.runtime.boot_id@, stored.runtime.home_identity@)
        == (fresh.runtime.sandbox_id@, fresh.runtime.runtime_id@, fresh.runtime.generation,
            fresh.runtime.boot_id@, fresh.runtime.home_identity@)
}

pub open spec fn select_native_workspace_pin_result(
    target: Option<bool>, stored: Option<WorkspaceCapturedPod<'_>>,
    fresh: Option<NativePinObservation<'_>>, result: NativeWorkspacePin,
) -> bool {
    let capturable = fresh matches Some(fresh) && fresh.matches_target;
    let saved = match stored {
        Some(stored) => match fresh {
            None => true,
            Some(fresh) => fresh.matches_target && same_captured_pod(stored, fresh.pod),
        },
        None => false,
    };
    let save = target != Some(false) && stored is None && capturable;
    let reuse = target == Some(true) && saved;
    let wait = stored is None && fresh is None;
    &&& (result is SaveCapture <==> save)
    &&& (result is ReuseCapture <==> reuse)
    &&& (result is WaitForCapture <==> wait)
    &&& (result is Refuse <==> !(save || reuse || wait))
}

}
