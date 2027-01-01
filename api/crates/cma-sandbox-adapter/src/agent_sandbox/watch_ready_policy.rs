//! Rules for the existing native single-object Watch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("watch_ready_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_name_nonempty_rule(name, result)))]
pub fn readiness_watch_name_nonempty(name: &str) -> bool {
    !name.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_selector_char_rule(code, result)))]
pub fn readiness_watch_selector_char(code: u32) -> bool {
    // Rust char::is_control uses Unicode General Category Cc, U+0000–001F and U+007F–009F.
    code > 0x1f
        && (code < 0x7f || code > 0x9f)
        && code != 44
        && code != 61
        && code != 92
        && code != 47
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_selector_rule(name@, result)))]
pub fn readiness_watch_selector_allowed(name: &str) -> bool {
    if !readiness_watch_name_nonempty(name) {
        return false;
    }
    let mut scalars = name.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant readiness_watch_selector_prefix(
            name@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)
        ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        if !readiness_watch_selector_char(scalar as u32) {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_resource_version_rule(observed, result)))]
pub fn readiness_watch_resource_version(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(version) if !version.is_empty() => Some(version),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_version_expired_rule(code, result)))]
pub fn readiness_watch_version_expired(code: u16) -> bool {
    code == 410
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_exact_name_rule(observed, expected, result)))]
pub fn readiness_watch_exact_name(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_initial_bookmark_rule(annotation, result)))]
pub fn readiness_watch_initial_bookmark(annotation: Option<&str>) -> bool {
    matches!(annotation, Some(value) if value == "true")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_clear_checkpoint_rule(expired, waiting_initial, result)))]
pub fn readiness_watch_clear_checkpoint(expired: bool, waiting_initial: bool) -> bool {
    expired || waiting_initial
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_deleted_changed_rule(had_current, was_synced, result)))]
pub fn readiness_watch_deleted_changed(had_current: bool, was_synced: bool) -> bool {
    had_current || !was_synced
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_new_incarnation_rule(previous, uid, generation, result)))]
pub fn readiness_watch_new_incarnation(
    previous: Option<(Option<&str>, Option<i64>)>,
    uid: Option<&str>,
    generation: Option<i64>,
) -> bool {
    let Some((old_uid, old_generation)) = previous else {
        return true;
    };
    old_generation != generation
        || match (old_uid, uid) {
            (Some(old), Some(current)) => old != current,
            (None, None) => false,
            _ => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_timeout_secs_rule(seconds, result)))]
pub fn readiness_watch_timeout_secs(seconds: u64) -> u32 {
    if seconds == 0 {
        1
    } else if seconds > 290 {
        290
    } else {
        seconds as u32
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_bookmark_rule(waiting, synced, initial_end, result)))]
pub fn readiness_watch_bookmark(
    waiting: bool,
    synced: bool,
    initial_end: bool,
) -> (bool, bool, bool) {
    if waiting && initial_end {
        (false, true, !synced)
    } else {
        (waiting, synced, false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_watch_error_rule(error, transient, result)))]
pub fn readiness_watch_error<E>(error: E, transient: bool) -> Result<(), E> {
    if transient {
        Ok(())
    } else {
        Err(error)
    }
}
