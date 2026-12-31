#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_upload_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentHomeMode {
    Legacy,
    Empty,
    Full,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AttachmentHomeAdmission<Home> {
    Unsupported,
    RuntimeChanged,
    Accepted(Home),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentProcessAdmission {
    Unsupported,
    ProcessChanged,
    Accepted,
}

// Rule — Require the full Home before matching the retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_home_admission_rule(home, observed, requested, result)))]
pub fn attachment_home_admission<Home>(
    home: Option<(Home, AttachmentHomeMode)>,
    observed: (&str, u64),
    requested: (&str, u64),
) -> AttachmentHomeAdmission<Home> {
    let Some((home, AttachmentHomeMode::Full)) = home else {
        return AttachmentHomeAdmission::Unsupported;
    };
    if observed.0 != requested.0 || observed.1 != requested.1 {
        return AttachmentHomeAdmission::RuntimeChanged;
    }
    AttachmentHomeAdmission::Accepted(home)
}

// Rule — Check upload support before the current boot and readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_process_admission_rule(supported, observed_boot, requested_boot, credential_ready, restore_pending, result)))]
pub fn attachment_process_admission(
    supported: bool,
    observed_boot: &str,
    requested_boot: &str,
    credential_ready: bool,
    restore_pending: bool,
) -> AttachmentProcessAdmission {
    if !supported {
        return AttachmentProcessAdmission::Unsupported;
    }
    if observed_boot != requested_boot || !credential_ready || restore_pending {
        return AttachmentProcessAdmission::ProcessChanged;
    }
    AttachmentProcessAdmission::Accepted
}
