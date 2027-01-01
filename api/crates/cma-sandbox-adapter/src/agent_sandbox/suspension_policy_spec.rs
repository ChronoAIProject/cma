verus! {

pub open spec fn suspend_permit_identity_matches_rule(
    runtime: &str, admitted_runtime: &str, uid: &str, admitted_uid: &str,
    generation: u64, version: &str, operation_id_valid: bool, result: bool,
) -> bool {
    result == (runtime@ == admitted_runtime@ && uid@ == admitted_uid@
        && generation > 0 && version@.len() > 0 && operation_id_valid)
}

pub open spec fn suspend_transition_version_route_rule(
    actual: Option<&str>, admitted: Option<&str>, result: TransitionVersion,
) -> bool {
    match actual {
        Some(version) if version@.len() > 0 => match admitted {
            Some(expected) if expected@ != version@ => result is Changed,
            _ => match result { TransitionVersion::Current(value) => value@ == version@, _ => false },
        },
        _ => result is Missing,
    }
}

pub open spec fn suspend_successor_matches_rule(previous: u64, next: u64, volumes: usize, requests_equal: bool, result: bool) -> bool {
    result == (next > previous && volumes > 0 && requests_equal)
}

pub open spec fn must_recheck_suspension_rule(verified: bool, elapsed_ns: u128, result: bool) -> bool {
    result == (!verified || elapsed_ns >= 5_000_000_000)
}

pub open spec fn suspension_owner_matches_rule(observed_uid: &str, uid: &str, result: bool) -> bool {
    result == (observed_uid@ == uid@)
}

pub open spec fn suspension_poll_action_rule(
    still_owned: bool, fresh: bool, rechecked: bool, pod_present: bool, result: SuspensionPollAction,
) -> bool {
    match result {
        SuspensionPollAction::Wait => still_owned,
        SuspensionPollAction::ConfirmMember => !still_owned && (!fresh || (!rechecked && pod_present)),
        SuspensionPollAction::Complete => !still_owned && fresh && (rechecked || !pod_present),
    }
}

pub open spec fn prepared_suspend_conflict_rule(status: Option<u16>, result: bool) -> bool {
    result == (status == Some(409))
}

pub open spec fn suspension_patch_uid_matches_rule(observed: Option<&str>, original: Option<&str>, result: bool) -> bool {
    result == match (observed, original) {
        (Some(observed), Some(original)) => observed@ == original@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn suspend_observed_mode_rule(mode: Option<&str>, result: SuspendObservedMode) -> bool {
    match mode {
        Some(mode) if mode@ == "Running"@ => result is Running,
        Some(mode) if mode@ == "Suspended"@ => result is Suspended,
        _ => result is Unsupported,
    }
}

}
