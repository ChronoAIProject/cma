//! Admission and confirmation decisions for a replacement conversation attachment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_attachment_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuccessorAdmission {
    Refuse,
    ObserveAuthority,
    ObserveCoordinator,
    Replace,
}

// Rule — The same Agent and protocol require a strictly newer epoch before either live read. Authority precedes coordinator readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures successor_admission_rule(previous, next, authority, coordinator, result)))]
pub fn successor_admission(
    previous: (&str, u64, u32),
    next: (&str, u64, u32),
    authority: Option<bool>,
    coordinator: Option<bool>,
) -> SuccessorAdmission {
    if previous.0 != next.0 || next.1 <= previous.1 || previous.2 != next.2 {
        return SuccessorAdmission::Refuse;
    }
    match authority {
        None => SuccessorAdmission::ObserveAuthority,
        Some(false) => SuccessorAdmission::Refuse,
        Some(true) => match coordinator {
            None => SuccessorAdmission::ObserveCoordinator,
            Some(false) => SuccessorAdmission::Refuse,
            Some(true) => SuccessorAdmission::Replace,
        },
    }
}

// Rule — An attached owner is available only while both its authority and coordinator are current.
#[cfg_attr(verus_keep_ghost, verus_spec(online => ensures attachment_online_rule(authority, coordinator, online)))]
pub fn attachment_online(authority: bool, coordinator: Option<bool>) -> bool {
    authority && coordinator == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentLeaseCheck {
    Refuse,
    ObserveAuthority,
    ObserveCoordinator,
    Confirm,
}

// Rule — After the captured Store read, confirm only strictly before the original deadline and after ordered revalidation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_lease_check_rule(remaining_ns, authority, coordinator, result)))]
pub fn attachment_lease_check(
    remaining_ns: Option<u128>,
    authority: Option<bool>,
    coordinator: Option<bool>,
) -> AttachmentLeaseCheck {
    if !matches!(remaining_ns, Some(remaining) if remaining > 0) {
        return AttachmentLeaseCheck::Refuse;
    }
    match authority {
        None => AttachmentLeaseCheck::ObserveAuthority,
        Some(false) => AttachmentLeaseCheck::Refuse,
        Some(true) => match coordinator {
            None => AttachmentLeaseCheck::ObserveCoordinator,
            Some(false) => AttachmentLeaseCheck::Refuse,
            Some(true) => AttachmentLeaseCheck::Confirm,
        },
    }
}
