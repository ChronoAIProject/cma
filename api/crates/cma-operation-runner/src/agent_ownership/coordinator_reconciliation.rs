//! Page-local foreign owner observations used to defer reconciliation.

use super::{remaining_ns, OwnershipToken};
use crate::ownership::{lease_span_is_live, reconciliation_owner_lifetime};
use cma_sandbox_domain::ownership::OwnershipError;
use cma_types::AgentId;
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    time::Duration,
};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("coordinator_reconciliation_spec.rs");

const OWNER_READ_BUDGET: Duration = Duration::from_millis(200);

/// A read-only lease observation with lifetime measured by the store clock.
pub struct ReconciliationOwner {
    pub token: OwnershipToken,
    pub remaining_ms: u64,
}

/// Page-local, single-use observations. They never authorize an effect.
#[derive(Default)]
pub struct ForeignReconciliationOwners {
    foreign: BTreeMap<AgentId, Instant>,
    unowned: BTreeSet<AgentId>,
}

impl ForeignReconciliationOwners {
    // formal: no decision — Borrow the candidates left unmatched by this page.
    pub fn unowned(&self) -> &BTreeSet<AgentId> {
        &self.unowned
    }
}

/// Read the current readiness, tracked slots and persisted owners for a reconciliation page.
pub trait ReconciliationSource: Sync {
    fn reconciliation_observation_ready(&self) -> bool;
    fn untracked_candidates<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> BTreeSet<AgentId>;
    fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> impl Future<Output = Result<Vec<ReconciliationOwner>, OwnershipError>> + Send;
    fn has_tracked_slot(&self, id: &AgentId) -> bool;
}

// Rule — A member with a skipped heartbeat cannot contribute a reconciliation observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_skips_result(skipped, result)))]
pub fn reconciliation_skips_allow_observation(skipped: u32) -> bool {
    skipped == 0
}

/// The next source of evidence for a reconciliation page.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReconciliationPage<Page> {
    Skip,
    CollectCandidates,
    ReadOwners,
    UseSupplied(Page),
}

// Rule — Check readiness before collecting candidates. Use the exact supplied page only for nonempty eligible candidates. Otherwise ask the Store.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_page_plan_result(ready, candidates_empty, supplied, result)))]
pub fn reconciliation_page_plan<Page>(
    ready: bool,
    candidates_empty: Option<bool>,
    supplied: Option<Page>,
) -> ReconciliationPage<Page> {
    if !ready {
        return ReconciliationPage::Skip;
    }
    match candidates_empty {
        None => ReconciliationPage::CollectCandidates,
        Some(true) => ReconciliationPage::Skip,
        Some(false) => match supplied {
            Some(page) => ReconciliationPage::UseSupplied(page),
            None => ReconciliationPage::ReadOwners,
        },
    }
}

// Rule — Only a successful Store reply supplies an owner page, even when that page is empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_read_page_result(reply, result)))]
pub fn reconciliation_read_page<Page, Error>(reply: Option<Result<Page, Error>>) -> Option<Page> {
    match reply {
        Some(Ok(page)) => Some(page),
        _ => None,
    }
}

/// The next eligibility check or result for a consumed foreign deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReconciliationDeferral<Deadline> {
    Skip,
    SampleSpan(Deadline),
    ReadReadiness,
    ReadTrackedSlot,
    DeferUntil(Deadline),
}

// Rule — A live foreign deadline defers only while the coordinator is ready and the exact Agent has no tracked slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_deferral_result(deadline, remaining_ns, ready, has_slot, result)))]
pub fn reconciliation_deferral<Deadline>(
    deadline: Option<Deadline>,
    remaining_ns: Option<i128>,
    ready: Option<bool>,
    has_slot: Option<bool>,
) -> ReconciliationDeferral<Deadline> {
    use ReconciliationDeferral::*;

    let Some(deadline) = deadline else {
        return Skip;
    };
    let Some(remaining) = remaining_ns else {
        return SampleSpan(deadline);
    };
    if !lease_span_is_live(remaining) {
        return Skip;
    }
    match ready {
        None => ReadReadiness,
        Some(false) => Skip,
        Some(true) => match has_slot {
            None => ReadTrackedSlot,
            Some(false) => DeferUntil(deadline),
            Some(true) => Skip,
        },
    }
}

// formal: blocked — Apply reconciliation_page_plan before the bounded Store await and reconciliation_read_page to its reply. Preserve first-row consumption and reconciliation_owner_lifetime. | coordinator_reconciliation::reconciliation_page_checks_first_row_and_consumes_each_live_observation_once
pub async fn observe_page_owners<'a>(
    source: &impl ReconciliationSource,
    instance_id: &str,
    candidates: impl IntoIterator<Item = &'a AgentId>,
    observed: Option<(Instant, Vec<ReconciliationOwner>)>,
) -> ForeignReconciliationOwners {
    let ready = source.reconciliation_observation_ready();
    if !matches!(
        reconciliation_page_plan::<()>(ready, None, None),
        ReconciliationPage::CollectCandidates
    ) {
        return ForeignReconciliationOwners::default();
    }
    let mut eligible = source.untracked_candidates(candidates);
    let (started, owners) = match reconciliation_page_plan(ready, Some(eligible.is_empty()), observed) {
        ReconciliationPage::UseSupplied(page) => page,
        ReconciliationPage::ReadOwners => {
            let ids: Vec<_> = eligible.iter().collect();
            let started = Instant::now();
            let reply =
                tokio::time::timeout(OWNER_READ_BUDGET, source.reconciliation_owners(&ids)).await;
            let Some(owners) = reconciliation_read_page(reply.ok()) else {
                return ForeignReconciliationOwners::default();
            };
            (started, owners)
        }
        ReconciliationPage::Skip | ReconciliationPage::CollectCandidates => {
            return ForeignReconciliationOwners::default();
        }
    };
    let mut observations = BTreeMap::new();
    for owner in owners {
        let token = owner.token;
        let removed_candidate = eligible.remove(&token.agent_id);
        let Some(remaining_ms) = reconciliation_owner_lifetime(
            removed_candidate,
            token.identity(),
            instance_id,
            owner.remaining_ms,
        ) else {
            continue;
        };
        // Start at the local instant before the query, so checkout,
        // execution and cursor waits can only shorten the observation.
        if let Some(deadline) = started.checked_add(Duration::from_millis(remaining_ms)) {
            observations.insert(token.agent_id, deadline);
        }
    }
    ForeignReconciliationOwners {
        foreign: observations,
        unowned: eligible,
    }
}

// formal: blocked — Consume the exact page entry once and use reconciliation_deferral to request the clock, readiness and tracked-slot observations in order. | coordinator_reconciliation::reconciliation_page_checks_first_row_and_consumes_each_live_observation_once
pub fn foreign_reconciliation_defer_until(
    source: &impl ReconciliationSource,
    owners: &mut ForeignReconciliationOwners,
    id: &AgentId,
) -> Option<Instant> {
    let deadline = owners.foreign.remove(id);
    let mut span = None;
    let mut ready = None;
    let mut has_slot = None;
    loop {
        match reconciliation_deferral(deadline, span, ready, has_slot) {
            ReconciliationDeferral::Skip => return None,
            ReconciliationDeferral::SampleSpan(deadline) => {
                span = Some(remaining_ns(deadline, Instant::now()));
            }
            ReconciliationDeferral::ReadReadiness => {
                ready = Some(source.reconciliation_observation_ready());
            }
            ReconciliationDeferral::ReadTrackedSlot => {
                has_slot = Some(source.has_tracked_slot(id));
            }
            ReconciliationDeferral::DeferUntil(deadline) => return Some(deadline),
        }
    }
}

/// Rule — A member contributes a reconciliation observation only while it serves and skipped no heartbeat.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures reconciliation_observed_result(serving, skipped, holds)))]
pub fn reconciliation_is_observed(serving: bool, skipped: u32) -> bool {
    serving && reconciliation_skips_allow_observation(skipped)
}
