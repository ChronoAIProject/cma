#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reclaimer_confirmation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReclaimerConfirmation {
    Absent,
    MissingUid,
    WaitForOriginal,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaimer_confirmation_rule(
    retained_uid, observed, result
)))]
pub fn reclaimer_confirmation(
    retained_uid: &str,
    observed: Option<Option<&str>>,
) -> ReclaimerConfirmation {
    match observed {
        None => ReclaimerConfirmation::Absent,
        Some(Some(uid)) if !uid.is_empty() => {
            if uid == retained_uid {
                ReclaimerConfirmation::WaitForOriginal
            } else {
                ReclaimerConfirmation::Absent
            }
        }
        Some(_) => ReclaimerConfirmation::MissingUid,
    }
}
