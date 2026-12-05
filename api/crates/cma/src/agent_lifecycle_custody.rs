use super::*;
use crate::{agent_manager::shard_router::DispatchRouting, store::LifecycleTakeover};
use layer2_core::StoreError;

pub(super) struct LifecycleRouting {
    member: String,
    routing: DispatchRouting,
    profiles: Arc<crate::store::MongoProfileStore>,
}

impl InlineAgentLifecycle {
    pub(crate) fn install_lifecycle_routing(
        &self,
        member: &str,
        routing: DispatchRouting,
        profiles: Arc<crate::store::MongoProfileStore>,
    ) -> Result<Arc<tokio::sync::Notify>, String> {
        self.custody
            .set(LifecycleRouting {
                member: member.to_owned(),
                routing,
                profiles,
            })
            .map_err(|_| "Agent lifecycle routing already installed".to_owned())?;
        Ok(Arc::clone(&self.takeover_wake))
    }

    pub(super) fn lifecycle_member(&self) -> Result<&str, StoreError> {
        let member = self.custody.get().map(|custody| custody.member.as_str());
        #[cfg(test)]
        let member = member.or(Some("lifecycle-fixture-member"));
        member
            .ok_or_else(|| StoreError::Unavailable("Agent lifecycle routing is unavailable".into()))
    }

    pub(super) fn lifecycle_profiles(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
    ) -> Arc<PrivateProfileCreationService> {
        match self.custody.get() {
            Some(custody) => self
                .profiles
                .with_store(Arc::new(custody.profiles.for_lifecycle(owner, lease))),
            None => Arc::clone(&self.profiles),
        }
    }

    pub(super) fn child_admission_token<'a>(&self, lease: &'a LifecycleLease) -> Option<&'a str> {
        self.custody.get().map(|_| lease.token.as_str())
    }

    pub(super) async fn lost_lifecycle_claims(&self) -> Result<Vec<LifecycleTakeover>, StoreError> {
        let Some((view, live)) = self.custody.get().and_then(|c| c.routing.lifecycle_scope())
        else {
            return Ok(Vec::new());
        };
        self.operations
            .discover_lost_claims(live, view.my_assigned_buckets(), view.is_rank_zero())
            .await
    }

    pub(super) async fn take_over_lifecycle(
        &self,
        claim: &LifecycleTakeover,
    ) -> Result<Option<crate::store::LifecycleRecord>, StoreError> {
        let Some(custody) = self.custody.get() else {
            return Ok(None);
        };
        let Some((view, live)) = custody.routing.lifecycle_scope() else {
            return Ok(None);
        };
        let assigned = claim.shard_id.map_or_else(
            || view.is_rank_zero(),
            |shard| view.my_assigned_buckets().binary_search(&shard).is_ok(),
        );
        if !assigned || live.contains(&claim.holder) {
            return Ok(None);
        }
        self.operations
            .take_over_verified_lifecycle(claim, &custody.member)
            .await
    }
}
