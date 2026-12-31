verus! {

pub open spec fn attachment_home_admission_rule<Home>(
    home: Option<(Home, AttachmentHomeMode)>,
    observed: (&str, u64),
    requested: (&str, u64),
    result: AttachmentHomeAdmission<Home>,
) -> bool {
    let full = home is Some && home->Some_0.1 is Full;
    let exact = observed.0@ == requested.0@ && observed.1 == requested.1;
    match result {
        AttachmentHomeAdmission::Unsupported => !full,
        AttachmentHomeAdmission::RuntimeChanged => full && !exact,
        AttachmentHomeAdmission::Accepted(selected) => full && exact && selected == home->Some_0.0,
    }
}

pub open spec fn attachment_process_admission_rule(
    supported: bool,
    observed_boot: &str,
    requested_boot: &str,
    credential_ready: bool,
    restore_pending: bool,
    result: AttachmentProcessAdmission,
) -> bool {
    let current = observed_boot@ == requested_boot@ && credential_ready && !restore_pending;
    match result {
        AttachmentProcessAdmission::Unsupported => !supported,
        AttachmentProcessAdmission::ProcessChanged => supported && !current,
        AttachmentProcessAdmission::Accepted => supported && current,
    }
}

}
