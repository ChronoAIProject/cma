#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_annotation_watch_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeWatchIdentity {
    Original,
    Changed,
    Missing,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_watch_binding_uid_rule(actual, expected, result)))]
pub fn home_watch_binding_uid(actual: Option<&str>, expected: &str) -> HomeWatchIdentity {
    match actual {
        Some(uid) if !uid.is_empty() && uid == expected => HomeWatchIdentity::Original,
        Some(uid) if !uid.is_empty() => HomeWatchIdentity::Changed,
        _ => HomeWatchIdentity::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_watch_can_read_rule(watch_only, result)))]
pub fn home_watch_can_read(watch_only: bool) -> bool {
    !watch_only
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_watch_clears_cursor_rule(code, result)))]
pub fn home_watch_clears_cursor(code: u16) -> bool {
    code == 410
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_watch_volume_matches_rule(name, expected, result)))]
pub fn home_watch_volume_matches(name: &str, expected: &str) -> bool {
    name == expected
}
