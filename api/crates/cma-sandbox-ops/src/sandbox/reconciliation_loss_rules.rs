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

// Rule — A scoped sweep may touch only a Sandbox assigned at its exact placement revision.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reconciliation_placement_rule(admitted, current, bucket, allowed)))]
pub fn reconciliation_placement_matches(
    admitted: u64,
    current: Option<(u64, &[u16])>,
    bucket: u16,
) -> bool {
    match current {
        Some((observed, buckets)) if observed == admitted => {
            crate::reconciliation_direct_attempt_rules::direct_bucket_assigned(buckets, bucket)
        }
        _ => false,
    }
}

// Rule — Retain only the exact observed rank-zero view at the admitted placement revision.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures reconciliation_rank_zero_rule(admitted, observed, selected)))]
pub fn reconciliation_rank_zero<View>(
    admitted: u64,
    observed: Option<(View, u64, bool)>,
) -> Option<View> {
    match observed {
        Some((view, revision, true)) if revision == admitted => Some(view),
        _ => None,
    }
}

// Rule — A leased orphan cleanup requires both its exact placement revision and its original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reconciliation_orphan_fence_rule(lease_revision, lease_fence, current_revision, current_fence, allowed)))]
pub fn reconciliation_orphan_fence(
    lease_revision: u64,
    lease_fence: u64,
    current_revision: u64,
    current_fence: Option<u64>,
) -> bool {
    lease_revision == current_revision && current_fence == Some(lease_fence)
}

// Rule — Only the original claimant's member in the current scope may proceed to confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reconciliation_orphan_member_rule(lease_member, current_member, allowed)))]
pub fn reconciliation_orphan_member(lease_member: &str, current_member: Option<&str>) -> bool {
    match current_member {
        Some(member) => member == lease_member,
        None => false,
    }
}

// Rule — Without a scoped sweep only the test fixture's zero-fence lease is current.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures reconciliation_unscoped_orphan_rule(test_fixture, fence, allowed)))]
pub fn reconciliation_unscoped_orphan(test_fixture: bool, fence: u64) -> bool {
    test_fixture && fence == 0
}

// Rule — Only a confirmed Store result may proceed to a fresh leader read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_confirmation_rule(confirmed, conflict, result)))]
pub fn reconciliation_confirmation<Error>(confirmed: bool, conflict: Error) -> Result<(), Error> {
    if confirmed {
        Ok(())
    } else {
        Err(conflict)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReconciliationEntry {
    Refused,
    Reuse,
    Reset,
}

// Rule — A production sweep requires placement and retained progress is valid only at its exact revision.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures reconciliation_entry_rule(test_fixture, router_present, revision, retained, entry)))]
pub fn reconciliation_entry(
    test_fixture: bool,
    router_present: bool,
    revision: Option<u64>,
    retained: Option<Option<u64>>,
) -> ReconciliationEntry {
    if revision.is_none() && (router_present || !test_fixture) {
        ReconciliationEntry::Refused
    } else if let Some(previous) = retained {
        if previous == revision {
            ReconciliationEntry::Reuse
        } else {
            ReconciliationEntry::Reset
        }
    } else {
        ReconciliationEntry::Reuse
    }
}

// Rule — The original scoped Authority page drains without a per-step deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(bounded => ensures reconciliation_step_deadline_rule(scoped, phase, bounded)))]
pub fn reconciliation_step_deadline(scoped: bool, phase: crate::rules::Phase) -> bool {
    !(scoped && matches!(phase, crate::rules::Phase::Authority))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrphanScanEntry {
    RunPhase,
    ConfirmClaim,
    Withdraw,
}

// Rule — An orphan scan needs a current claim when routed and stops when orphan inventory is disabled.
#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures orphan_scan_entry_rule(phase, disabled, scoped, fence, entry)))]
pub fn orphan_scan_entry(
    phase: crate::rules::Phase,
    disabled: bool,
    scoped: bool,
    fence: Option<u64>,
) -> OrphanScanEntry {
    if !phase.is_orphan_scan() {
        OrphanScanEntry::RunPhase
    } else if disabled || (scoped && fence.is_none()) {
        OrphanScanEntry::Withdraw
    } else if scoped {
        OrphanScanEntry::ConfirmClaim
    } else {
        OrphanScanEntry::RunPhase
    }
}

// Rule — Discard only orphan inventory, returning it to inventory with authority or to maintenance without authority.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures orphan_inventory_reset_rule(phase, authorized, next)))]
pub fn orphan_inventory_reset(
    phase: crate::rules::Phase,
    authorized: bool,
) -> Option<crate::rules::Phase> {
    if !phase.is_orphan_scan() {
        None
    } else if authorized {
        Some(crate::rules::Phase::OrphanInventory)
    } else {
        Some(crate::rules::Phase::PlatformSpend)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct OrphanHomeLease<'a> {
    pub member: &'a str,
    pub revision: u64,
    pub fence: u64,
}

// Rule — Use the original scoped member, revision and fence, or the existing unscoped fixture lease.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures orphan_home_lease_rule(scope, fence, lease)))]
pub fn orphan_home_lease(
    scope: Option<(&str, u64)>,
    fence: Option<u64>,
) -> Result<OrphanHomeLease<'_>, ()> {
    match scope {
        Some((member, revision)) => match fence {
            Some(fence) => Ok(OrphanHomeLease {
                member,
                revision,
                fence,
            }),
            None => Err(()),
        },
        None => Ok(OrphanHomeLease {
            member: "fixture-member",
            revision: 0,
            fence: 0,
        }),
    }
}

// Rule — Only the last durable custody page advances the orphan scan to runtime cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures orphan_custody_page_end_rule(next, phase)))]
pub fn orphan_custody_page_end<Cursor>(next: &Option<Cursor>) -> Option<crate::rules::Phase> {
    if next.is_none() {
        Some(crate::rules::Phase::Runtimes)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OrphanCustodyFailure<Error> {
    Corrupt,
    Other(Error),
}

// Rule — Retain the original readable custody, withhold corrupt custody, and return all other read errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_custody_read_rule(read, result)))]
pub fn orphan_custody_read<Page, Error>(
    read: Result<Page, OrphanCustodyFailure<Error>>,
) -> Result<Option<Page>, Error> {
    match read {
        Ok(page) => Ok(Some(page)),
        Err(OrphanCustodyFailure::Corrupt) => Ok(None),
        Err(OrphanCustodyFailure::Other(error)) => Err(error),
    }
}

// Rule — A binding pass visits only the original Inventory and Authority phases.
#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures reconciliation_binding_phase_rule(phase, binding)))]
pub fn reconciliation_binding_phase(phase: crate::rules::Phase) -> bool {
    matches!(
        phase,
        crate::rules::Phase::Inventory | crate::rules::Phase::Authority
    )
}

// Rule — Only a retained tail step queues a new binding refresh before it waits.
#[cfg_attr(verus_keep_ghost, verus_spec(queue => ensures reconciliation_queue_refresh_rule(refreshing, phase, queue)))]
pub fn reconciliation_queue_refresh(refreshing: bool, phase: crate::rules::Phase) -> bool {
    !refreshing && !reconciliation_binding_phase(phase)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ReconciliationRefreshFinish {
    pub clear_refresh: bool,
    pub complete: bool,
}

// Rule — Clear a refresh after its binding phases and complete the sweep only with no remaining refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_refresh_finish_rule(refresh, sweep, result)))]
pub fn reconciliation_refresh_finish(
    refresh: Option<crate::rules::Phase>,
    sweep: crate::rules::Phase,
) -> ReconciliationRefreshFinish {
    let clear_refresh = match refresh {
        Some(phase) => !reconciliation_binding_phase(phase),
        None => false,
    };
    ReconciliationRefreshFinish {
        clear_refresh,
        complete: (refresh.is_none() || clear_refresh)
            && matches!(sweep, crate::rules::Phase::Complete),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OrphanFenceChange {
    Unchanged,
    Lost,
    Acquired(u64),
}

// Rule — Replace the current orphan fence only when the exact renewed fence differs.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures orphan_fence_change_rule(original, renewed, change)))]
pub fn orphan_fence_change(original: Option<u64>, renewed: Option<u64>) -> OrphanFenceChange {
    if original == renewed {
        OrphanFenceChange::Unchanged
    } else if let Some(fence) = renewed {
        OrphanFenceChange::Acquired(fence)
    } else {
        OrphanFenceChange::Lost
    }
}

// Rule — Retain the original renewed fence only while the exact leader remains current.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures orphan_renewed_fence_rule(renewed, leader_current, selected)))]
pub fn orphan_renewed_fence(renewed: u64, leader_current: bool) -> Option<u64> {
    if leader_current {
        Some(renewed)
    } else {
        None
    }
}
