use std::collections::BTreeSet;

use super::*;

const OWNER_READ_BUDGET: Duration = Duration::from_millis(200);

/// Page-local, single-use observations. They never authorize an effect.
#[derive(Default)]
pub struct ForeignReconciliationOwners {
    foreign: BTreeMap<AgentId, Instant>,
    #[doc(hidden)]
    pub unowned: BTreeSet<AgentId>,
}

impl OwnershipCoordinator {
    /// An unowned Agent only needs its preferred member to check the
    /// queued prompt. This scheduling hint never authorizes a claim.
    #[doc(hidden)]
    pub fn defer_unowned_prompt(&self, id: &AgentId, parent: &crate::SandboxId) -> bool {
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
        if now >= view.valid_until {
            return false;
        }
        let elapsed = now
            .saturating_duration_since(view.sample_started_at)
            .as_millis() as i64;
        matches!(
            placement.preferred_member(parent, &view.membership),
            Ok(Some(preferred))
                if preferred.instance_id != self.instance_id
                    && preferred.can_claim(view.membership.now_ms.saturating_add(elapsed))
        )
    }

    pub async fn observe_foreign_reconciliation_owners<'a>(
        &self,
        candidates: impl IntoIterator<Item = &'a AgentId>,
    ) -> ForeignReconciliationOwners {
        self.observe_page_owners(candidates, None).await
    }

    #[doc(hidden)]
    pub async fn observe_page_owners<'a>(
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
            if !eligible.remove(&token.agent_id)
                || token.protocol != super::super::PROTOCOL_VERSION
                || token.epoch == 0
                || token.instance_id.is_empty()
                || token.instance_id == self.instance_id
            {
                continue;
            }
            // Start at the local instant before the query, so checkout,
            // execution and cursor waits can only shorten the observation.
            if let Some(deadline) = started.checked_add(Duration::from_millis(owner.remaining_ms)) {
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

    pub fn foreign_reconciliation_defer_until(
        &self,
        owners: &mut ForeignReconciliationOwners,
        id: &AgentId,
    ) -> Option<Instant> {
        owners.foreign.remove(id).filter(|deadline| {
            Instant::now() < *deadline
                && self.reconciliation_observation_ready()
                && !self.owned.lock().unwrap().contains_key(id)
        })
    }

    fn reconciliation_observation_ready(&self) -> bool {
        self.is_ready() && self.skipped_heartbeats.load(Ordering::Acquire) == 0
    }
}
