//! Retained-binding loss and startup page decisions.

use crate::{retry_rules::LossKind, rules::byte_prefix};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_loss_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupPage<Cursor> {
    Settled { next: Option<Cursor> },
    Retry,
    AuthorityLost,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StartupPageProgress<Cursor, E> {
    AuthorityLost,
    Error(E),
    Retry,
    ContinueAt(usize),
    Finished(Option<Cursor>),
}

// Rule — Authority loss and the original first error precede progress through the contiguous settled prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures startup_page_progress_rule(current, first_error, items, prefix, deferred, next, progress)))]
pub fn startup_page_progress<Cursor, E>(
    current: bool,
    first_error: Option<E>,
    items: usize,
    prefix: usize,
    deferred: usize,
    next: Option<Cursor>,
) -> StartupPageProgress<Cursor, E> {
    if !current {
        return StartupPageProgress::AuthorityLost;
    }
    if let Some(error) = first_error {
        return StartupPageProgress::Error(error);
    }
    if deferred != 0 || (prefix == 0 && items != 0) {
        StartupPageProgress::Retry
    } else if prefix < items {
        StartupPageProgress::ContinueAt(prefix - 1)
    } else {
        StartupPageProgress::Finished(next)
    }
}

// Rule — Only a Home and the actual native runtime handle permit retaining the binding.
#[cfg_attr(verus_keep_ghost, verus_spec(retain => ensures retain_lost_binding_rule(home, runtime, retain)))]
pub fn retain_lost_binding(home: bool, runtime: Option<&[u8]>) -> bool {
    if !home {
        return false;
    }
    match runtime {
        Some(handle) => byte_prefix(handle, b"agent-sandbox:"),
        None => false,
    }
}

// Rule — Return the exact supplied publisher only when its membership is registered.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures registered_loss_publisher_rule(publisher, selected)))]
pub fn registered_loss_publisher<T: Copy>(publisher: Option<(T, bool)>) -> Option<T> {
    match publisher {
        Some((publisher, true)) => Some(publisher),
        _ => None,
    }
}

// Rule — A committed recovery or failure handles the observed loss.
#[cfg_attr(verus_keep_ghost, verus_spec(handled => ensures handled_loss_rule(outcome, handled)))]
pub fn handled_loss(outcome: LossKind) -> bool {
    matches!(outcome, LossKind::RecoveryScheduled | LossKind::Failed)
}

// Rule — Only registered membership at an unfinished placement revision uses startup recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(startup => ensures startup_loss_page_rule(registered, started, placement_revision, startup)))]
pub fn startup_loss_page(registered: bool, started: Option<u64>, placement_revision: u64) -> bool {
    registered && started != Some(placement_revision)
}

// Rule — Only a settled final page completes its exact placement revision.
#[cfg_attr(verus_keep_ghost, verus_spec(completed => ensures completed_loss_revision_rule(placement_revision, page, completed)))]
pub fn completed_loss_revision<Cursor>(
    placement_revision: u64,
    page: &StartupPage<Cursor>,
) -> Option<u64> {
    match page {
        StartupPage::Settled { next: None } => Some(placement_revision),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AUTHORITY_PAGE_RETRIES: u8 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingPageAction<Cursor> {
    Settled {
        next: Option<Cursor>,
        phase: Option<crate::rules::Phase>,
    },
    Retry {
        attempts: u8,
    },
    Exhausted {
        attempts: u8,
        phase: crate::rules::Phase,
    },
    AuthorityLost,
}

// Rule — Advance the original settled cursor, spend one bounded retry, or hold all progress when authority is lost.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures binding_page_action_rule(&page, retries, orphan_fence, &action)))]
pub fn binding_page_action<Cursor>(
    page: StartupPage<Cursor>,
    retries: u8,
    orphan_fence: Option<u64>,
) -> BindingPageAction<Cursor> {
    use crate::rules::Phase;

    match page {
        StartupPage::Settled { next } => {
            let phase = if next.is_some() {
                None
            } else if orphan_fence.is_some() {
                Some(Phase::OrphanInventory)
            } else {
                Some(Phase::PlatformSpend)
            };
            BindingPageAction::Settled { next, phase }
        }
        StartupPage::Retry => {
            let attempts = retries.saturating_add(1);
            if attempts < MAX_AUTHORITY_PAGE_RETRIES {
                BindingPageAction::Retry { attempts }
            } else {
                BindingPageAction::Exhausted {
                    attempts,
                    phase: Phase::PlatformSpend,
                }
            }
        }
        StartupPage::AuthorityLost => BindingPageAction::AuthorityLost,
    }
}
