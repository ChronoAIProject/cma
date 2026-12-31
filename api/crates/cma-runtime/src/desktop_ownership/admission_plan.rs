//! Preserve challenge admission and the first takeover effects.

use crate::desktop_admission::{desktop_new_epoch, DesktopSession};
use crate::desktop_custody::desktop_next_revision;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures desktop_challenge_request_rule(sandbox, receiver, runtime, valid)))]
pub fn desktop_challenge_request(sandbox: &str, receiver: &str, runtime: &str) -> bool {
    if sandbox != receiver {
        return false;
    }
    let bytes = runtime.as_bytes();
    let size = bytes.len();
    if size > 512 {
        return false;
    }
    let mut remaining = runtime.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            sandbox@ == receiver@,
            runtime.spec_bytes().len() <= 512,
            challenge_blank_prefix(runtime@, vstd::std_specs::iter::IteratorSpec::remaining(&remaining)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&remaining).len()
    ))]
    loop {
        let Some(scalar) = remaining.next() else {
            return false;
        };
        if !scalar.is_whitespace() {
            return true;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopConfirmationMode<T> {
    Fresh,
    Renewal(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures desktop_confirmation_mode_rule(previous, mode)))]
pub fn desktop_confirmation_mode<T>(previous: Option<T>) -> DesktopConfirmationMode<T> {
    match previous {
        None => DesktopConfirmationMode::Fresh,
        Some(owner) => DesktopConfirmationMode::Renewal(owner),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopTakeover {
    Stale,
    ClearDeadlineAndRefuse,
    Advance(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures desktop_takeover_rule(retained, offered, revision, plan)))]
pub fn desktop_takeover(
    retained: Option<u64>,
    offered: DesktopSession<'_>,
    revision: u64,
) -> DesktopTakeover {
    if !desktop_new_epoch(retained, offered.epoch) {
        return DesktopTakeover::Stale;
    }
    match desktop_next_revision(revision) {
        Some(next) => DesktopTakeover::Advance(next),
        None => DesktopTakeover::ClearDeadlineAndRefuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DesktopTakeoverWrite {
    TombstoneBeforeDrain,
    InstallDirectly,
}

#[cfg_attr(verus_keep_ghost, verus_spec(write => ensures desktop_takeover_write_rule(tasks_empty, write)))]
pub fn desktop_takeover_write(tasks_empty: bool) -> DesktopTakeoverWrite {
    if tasks_empty {
        DesktopTakeoverWrite::InstallDirectly
    } else {
        DesktopTakeoverWrite::TombstoneBeforeDrain
    }
}
