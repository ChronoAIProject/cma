//! Native Claim custody and error order for recovery of an existing VCT.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_vct_recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_claim_name_rule(original, desired, result)))]
pub fn native_recovery_claim_name(original: &str, desired: &str) -> bool {
    original == desired
}

/// Keep the original rendered name unless the receipt names this exact v2 Claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_receipt_claim_name_rule(legacy, observed, v2, result)))]
pub fn native_receipt_claim_name(
    legacy: Option<String>,
    observed: &str,
    v2: String,
) -> Option<String> {
    if native_recovery_claim_name(observed, v2.as_str()) {
        Some(v2)
    } else {
        legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_live_rule(observed, result)))]
pub fn native_recovery_live<T>(observed: Option<(T, bool)>) -> Option<T> {
    match observed {
        Some((object, false)) => Some(object),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_uid_rule(observed, original, result)))]
pub fn native_recovery_uid(observed: Option<&str>, original: &str) -> bool {
    matches!(observed, Some(uid) if uid == original)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_origin_rule(request_matches, observed_uid, original_uid, observed_name, original_name, result)))]
pub fn native_recovery_origin(
    request_matches: bool,
    observed_uid: &str,
    original_uid: &str,
    observed_name: Option<&str>,
    original_name: Option<&str>,
) -> bool {
    request_matches
        && observed_uid == original_uid
        && match original_name {
            None => true,
            Some(original) => matches!(observed_name, Some(observed) if observed == original),
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MemberSpecError<E> {
    Drifted,
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_spec_rule(observed, result)))]
pub fn native_recovery_spec<E>(
    observed: Result<bool, MemberSpecError<E>>,
) -> Result<Option<bool>, E> {
    match observed {
        Ok(true) => Ok(Some(false)),
        Ok(false) => Ok(None),
        Err(MemberSpecError::Drifted) => Ok(Some(true)),
        Err(MemberSpecError::Refused(error)) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_recovery_attachment_rule(drifted, attachment, drift, result)))]
pub fn native_recovery_attachment<T, E>(
    drifted: bool,
    attachment: Result<T, E>,
    drift: E,
) -> Result<T, E> {
    let attachment = attachment?;
    if drifted {
        Err(drift)
    } else {
        Ok(attachment)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures known_native_home_origin_rule(observed, result)))]
pub fn known_native_home_origin<T>(observed: Option<(T, bool)>) -> Result<Option<T>, ()> {
    match observed {
        None => Ok(None),
        Some((origin, true)) => Ok(Some(origin)),
        Some((_, false)) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_native_attachment_rule(ready, attachment, result)))]
pub fn ready_native_attachment<T>(ready: bool, attachment: T) -> Option<T> {
    if ready {
        Some(attachment)
    } else {
        None
    }
}
