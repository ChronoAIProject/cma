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

// formal: blocked — Preserve the bounded store read and Tokio deadline projection while applying reconciliation_owner_lifetime to the first row for each eligible Agent. | reconciliation_owner_page_consumes_the_first_row_even_if_refused
pub async fn observe_page_owners<'a>(
    source: &impl ReconciliationSource,
    instance_id: &str,
    candidates: impl IntoIterator<Item = &'a AgentId>,
    observed: Option<(Instant, Vec<ReconciliationOwner>)>,
) -> ForeignReconciliationOwners {
    if !source.reconciliation_observation_ready() {
        return ForeignReconciliationOwners::default();
    }
    let mut eligible = source.untracked_candidates(candidates);
    if eligible.is_empty() {
        return ForeignReconciliationOwners::default();
    }
    let (started, owners) = if let Some(observed) = observed {
        observed
    } else {
        let ids: Vec<_> = eligible.iter().collect();
        let started = Instant::now();
        let Ok(Ok(owners)) =
            tokio::time::timeout(OWNER_READ_BUDGET, source.reconciliation_owners(&ids)).await
        else {
            return ForeignReconciliationOwners::default();
        };
        (started, owners)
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

// formal: blocked — Consume the page entry before sampling Tokio time and applying lease_span_is_live, then check readiness and the local slot. | reconciliation_owner_observation_is_single_use_at_the_exact_cutoff
pub fn foreign_reconciliation_defer_until(
    source: &impl ReconciliationSource,
    owners: &mut ForeignReconciliationOwners,
    id: &AgentId,
) -> Option<Instant> {
    owners.foreign.remove(id).filter(|deadline| {
        lease_span_is_live(remaining_ns(*deadline, Instant::now()))
            && source.reconciliation_observation_ready()
            && !source.has_tracked_slot(id)
    })
}
