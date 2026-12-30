use std::collections::BTreeSet;

use super::super::remaining_ns;
use super::*;
use cma_operation_runner::ownership::{
    lease_span_is_live, preferred_reconciliation_defer, reconciliation_owner_lifetime,
};

const OWNER_READ_BUDGET: Duration = Duration::from_millis(200);

/// Page-local, single-use observations. They never authorize an effect.
#[derive(Default)]
pub struct ForeignReconciliationOwners {
    foreign: BTreeMap<AgentId, Instant>,
    pub(crate) unowned: BTreeSet<AgentId>,
}

impl OwnershipCoordinator {
    /// An unowned Agent only needs its preferred member to check the
    /// queued prompt. This scheduling hint never authorizes a claim.
    // formal: blocked — Retain the placement read, owned-slot guard, and observed clock. | foreign_prompt_preference_obeys_capacity_and_exact_view_expiry
    pub(crate) fn defer_unowned_prompt(&self, id: &AgentId, parent: &crate::SandboxId) -> bool {
        let Some(placement) = self.store.parent_placement() else {
            return false;
        };
        if !self.reconciliation_observation_ready() || self.owned.lock().unwrap().contains_key(id) {
            return false;
        }
        let updates = self.membership_updates.borrow();
        let MembershipUpdate::Confirmed(view) = &*updates else {
            return false;
        };
        let now = Instant::now();
        if !lease_span_is_live(remaining_ns(view.valid_until, now)) {
            return false;
        }
        let elapsed = now
            .saturating_duration_since(view.sample_started_at)
            .as_millis() as i64;
        preferred_reconciliation_defer(
            placement.preferred_member(parent, &view.membership),
            &self.instance_id,
            view.membership.now_ms,
            elapsed,
        )
    }

    pub async fn observe_foreign_reconciliation_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> ForeignReconciliationOwners {
        self.observe_page_owners(candidates, None).await
    }

    // formal: blocked — Keep the bounded store read, first-row set removal, and Tokio deadline projection around the runner decision. | reconciliation_owner_page_consumes_the_first_row_even_if_refused
    pub(crate) async fn observe_page_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
        observed: Option<(Instant, Vec<super::super::ReconciliationOwner>)>,
    ) -> ForeignReconciliationOwners {
        if !self.reconciliation_observation_ready() {
            return ForeignReconciliationOwners::default();
        }
        // Ordinary acquisition handles every tracked slot, including revoked
        // authorities and unresolved cancelled receivers.
        let mut eligible: BTreeSet<_> = {
            let owned = self.owned.lock().unwrap();
            candidates
                .into_iter()
                .filter(|id| !owned.contains_key(*id))
                .cloned()
                .collect()
        };
        if eligible.is_empty() {
            return ForeignReconciliationOwners::default();
        }
        let (started, owners) = if let Some(observed) = observed {
            observed
        } else {
            let ids: Vec<_> = eligible.iter().collect();
            let started = Instant::now();
            let Ok(Ok(owners)) =
                tokio::time::timeout(OWNER_READ_BUDGET, self.store.reconciliation_owners(&ids))
                    .await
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
                &self.instance_id,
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

    pub fn defer_reconciliation_for_foreign_owner(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> bool {
        self.foreign_reconciliation_defer_until(owners, id)
            .is_some()
    }

    // formal: blocked — Consume the map entry before sampling the signed span, readiness and local slot. | reconciliation_owner_observation_is_single_use_at_the_exact_cutoff
    pub fn foreign_reconciliation_defer_until(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> Option<Instant> {
        owners.foreign.remove(id).filter(|deadline| {
            lease_span_is_live(remaining_ns(*deadline, Instant::now()))
                && self.reconciliation_observation_ready()
                && !self.owned.lock().unwrap().contains_key(id)
        })
    }

    fn reconciliation_observation_ready(&self) -> bool {
        self.is_ready() && self.skipped_heartbeats.load(Ordering::Acquire) == 0
    }
}
