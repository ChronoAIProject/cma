//! Decisions that protect exact-target index drops and their durable settlement.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("index_abort_spec.rs");

/// The identity and phase decoded from the first recorded build attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreviousAttempt<'a> {
    pub image: Option<&'a str>,
    pub fence: Option<i64>,
    pub outcome: Option<&'a str>,
}

/// Rule — Require an incomplete manifest and its first running or failed attempt with the exact identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    index_abort_predecessor_rule(completed, previous, image, fence, result)
))]
pub fn require_predecessor(
    completed: Option<bool>,
    previous: Option<PreviousAttempt<'_>>,
    image: &str,
    fence: i64,
) -> Result<(), &'static str> {
    if completed != Some(false) {
        return Err("completed manifest requires reviewed forward recovery");
    }
    let previous = previous.ok_or("abort requires an existing build attempt")?;
    let image_matches = match previous.image {
        Some(observed) => observed == image,
        None => false,
    };
    let active = match previous.outcome {
        Some(outcome) => outcome == "running" || outcome == "failed",
        None => false,
    };
    if !image_matches || previous.fence != Some(fence) || !active {
        return Err("abort attempt identity does not match");
    }
    Ok(())
}

/// Rule — Dispatch only for an exact visible target, preserving inventory errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_abort_visible_rule(pending, result)))]
pub fn require_visible(pending: Result<usize, &'static str>) -> Result<(), &'static str> {
    match pending {
        Ok(0) => Ok(()),
        Ok(_) => Err("abort target is not visible; reconcile server build state"),
        Err(reason) => Err(reason),
    }
}

/// Rule — A write concern error field prevents settling the drop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_abort_acknowledged_rule(concern_error, result)))]
pub fn require_acknowledged(concern_error: bool) -> Result<(), &'static str> {
    if concern_error {
        Err("index drop acknowledgement uncertain; destructive barrier retained for reviewed forward recovery")
    } else {
        Ok(())
    }
}

/// Rule — The post-drop inventory must report exactly one missing definition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures index_abort_absent_rule(pending, result)))]
pub fn require_absent(pending: usize) -> Result<(), &'static str> {
    if pending == 1 {
        Ok(())
    } else {
        Err("index remains after drop; destructive barrier retained for server reconciliation")
    }
}
