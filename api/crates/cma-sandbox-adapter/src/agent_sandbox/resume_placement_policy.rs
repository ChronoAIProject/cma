//! Pure decisions for a native Sandbox's retained node preference.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resume_placement_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_identity_rule(observed, retained, result)))]
pub fn placement_identity(observed: Option<&str>, retained: &str) -> bool {
    match observed {
        Some(value) => value == retained,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_bound_rule(deleting, phase, result)))]
pub fn placement_bound(deleting: bool, phase: Option<&str>) -> bool {
    !deleting && placement_identity(phase, "Bound")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_matches_rule(deleting, observed, retained, status, result)))]
pub fn attachment_matches(
    deleting: bool,
    observed: (&str, &str, Option<&str>),
    retained: (&str, &str, &str),
    status: Option<(bool, bool)>,
) -> bool {
    !deleting
        && observed.0 == retained.0
        && observed.1 == retained.1
        && placement_identity(observed.2, retained.2)
        && matches!(status, Some((true, false)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_request_matches_rule(observed, retained, result)))]
pub fn placement_request_matches(
    observed: (Option<u64>, Option<&str>),
    retained: (u64, &str),
) -> bool {
    observed.0 == Some(retained.0) && placement_identity(observed.1, retained.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_home_matches_rule(observed, retained, result)))]
pub fn placement_home_matches(observed: (&str, &str), retained: (&str, &str)) -> bool {
    observed.0 == retained.0 && observed.1 == retained.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_advances_rule(predecessor, successor, result)))]
pub fn placement_advances(predecessor: u64, successor: u64) -> bool {
    predecessor < successor
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_is_fresh_rule(now, observed, result)))]
pub fn pause_is_fresh(now: Option<u64>, observed: u64) -> bool {
    match now {
        Some(now) if now >= observed => now - observed <= 60_000,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_record_fits_rule(bytes, result)))]
pub fn placement_record_fits(bytes: usize) -> bool {
    bytes <= 2048
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_pod_live_rule(owned, deleting, uid, result)))]
pub fn placement_pod_live(owned: bool, deleting: bool, uid: Option<&str>) -> bool {
    owned && !deleting && uid.is_some()
}

// Kubernetes DNS subdomain names and retained attachment identifiers use this byte limit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const PLACEMENT_NAME_MAX_BYTES: usize = 253;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_attachment_uid_rule(bytes, contains_control, result)))]
pub fn placement_attachment_uid(bytes: usize, contains_control: bool) -> bool {
    bytes > 0 && bytes <= PLACEMENT_NAME_MAX_BYTES && !contains_control
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_node_name_rule(bytes, labels_valid, result)))]
pub fn placement_node_name(bytes: usize, labels_valid: bool) -> bool {
    bytes <= PLACEMENT_NAME_MAX_BYTES && labels_valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures placement_native_record_rule(decoded, native_vct, result)))]
pub fn placement_native_record<T>(decoded: Option<T>, native_vct: bool) -> Result<Option<T>, ()> {
    match decoded {
        Some(_) if !native_vct => Err(()),
        _ => Ok(decoded),
    }
}
