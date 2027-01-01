verus! {

pub open spec fn workspace_receiver_parent_rule(status: SandboxStatus, result: bool) -> bool {
    result <==> status is Active || status is Provisioning
}

pub open spec fn workspace_receiver_handle_rule(expected: &str, confirmed: &str, result: bool) -> bool {
    result == (expected@ == confirmed@)
}

pub open spec fn workspace_receiver_lease_rule(now_to_deadline: Ordering, result: bool) -> bool {
    (!result) == (now_to_deadline == Ordering::Equal || now_to_deadline == Ordering::Greater)
}

pub open spec fn workspace_owner_entry_rule<T>(
    custody: Option<T>,
    status: SandboxStatus,
    result: WorkspaceOwnerEntry<T>,
) -> bool {
    match custody {
        None => result is Unowned,
        Some(custody) => if status is Active || status is Provisioning {
            result == WorkspaceOwnerEntry::Confirm(custody)
        } else {
            result is Refused
        },
    }
}

pub open spec fn workspace_owner_check_rule(
    expected: &str,
    confirmed: &str,
    left: Option<Ordering>,
    result: WorkspaceOwnerCheck,
) -> bool {
    if expected@ != confirmed@ {
        result is Refused
    } else {
        match left {
            None => result is ReadClock,
            Some(Ordering::Less) => result is Confirmed,
            Some(_) => result is Refused,
        }
    }
}

}
