verus! {

pub open spec fn successor_admission_rule(
    previous: (&str, u64, u32), next: (&str, u64, u32), authority: Option<bool>,
    coordinator: Option<bool>, result: SuccessorAdmission,
) -> bool {
    let exact = previous.0@ == next.0@ && previous.2 == next.2 && previous.1 < next.1;
    match result {
        SuccessorAdmission::Refuse => !exact || authority == Some(false)
            || (authority == Some(true) && coordinator == Some(false)),
        SuccessorAdmission::ObserveAuthority => exact && authority is None,
        SuccessorAdmission::ObserveCoordinator => exact && authority == Some(true) && coordinator is None,
        SuccessorAdmission::Replace => exact && authority == Some(true) && coordinator == Some(true),
    }
}

pub open spec fn attachment_online_rule(authority: bool, coordinator: Option<bool>, online: bool) -> bool {
    online <==> authority && coordinator is Some && coordinator->0
}

pub open spec fn attachment_lease_check_rule(
    remaining_ns: Option<u128>, authority: Option<bool>, coordinator: Option<bool>, result: AttachmentLeaseCheck,
) -> bool {
    let live_window = remaining_ns is Some && remaining_ns->0 > 0;
    match result {
        AttachmentLeaseCheck::Confirm => live_window && authority == Some(true) && coordinator == Some(true),
        AttachmentLeaseCheck::ObserveAuthority => live_window && authority is None,
        AttachmentLeaseCheck::ObserveCoordinator => live_window && authority == Some(true) && coordinator is None,
        AttachmentLeaseCheck::Refuse => !live_window || authority == Some(false)
            || (authority == Some(true) && coordinator == Some(false)),
    }
}

}
