use super::*;
use crate::agent_manager::shard_router::ShardView;
use crate::{agent_manager::shard_router::DispatchRouting, store::LifecycleTakeover};
use cma_sandbox_ops::agent_lifecycle_custody::{
    self as ops, LifecycleCustodyStore, LifecyclePlacement, LifecycleScope, LifecycleTakeoverClaim,
};
use cma_sandbox_ops::lifecycle_route_rules::{lifecycle_child_admission, lifecycle_route_member, lifecycle_routing_effect, LifecycleRoutingEffect};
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

    // formal: core — Pass the original installed member and caller data verbatim. | lifecycle_route_rules::lifecycle_route_member
    pub(super) fn lifecycle_member(&self) -> Result<&str, StoreError> {
        let member = self.custody.get().map(|custody| custody.member.as_str());
        #[cfg(test)]
        let fixture = Some("lifecycle-fixture-member");
        #[cfg(not(test))]
        let fixture = None;
        lifecycle_route_member(member, fixture)
            .ok_or_else(|| StoreError::Unavailable("Agent lifecycle routing is unavailable".into()))
    }

    pub(super) fn lifecycle_profiles(
        &self,
        owner: &SubjectId,
        lease: &LifecycleLease,
    ) -> Arc<PrivateProfileCreationService> {
        match lifecycle_routing_effect(self.custody.get()) {
            LifecycleRoutingEffect::Scoped(custody) => self
                .profiles
                .with_store(Arc::new(custody.profiles.for_lifecycle(owner, lease))),
            LifecycleRoutingEffect::Unscoped => Arc::clone(&self.profiles),
        }
    }

    // formal: core — Pass the original installed member and caller data verbatim. | lifecycle_route_rules::lifecycle_child_admission
    pub(super) fn child_admission_token<'a>(&self, lease: &'a LifecycleLease) -> Option<&'a str> {
        lifecycle_child_admission(
            self.custody.get().map(|custody| custody.member.as_str()),
            lease.token.as_str(),
        )
    }

    pub(super) async fn lost_lifecycle_claims(&self) -> Result<Vec<LifecycleTakeover>, StoreError> {
        ops::lost_lifecycle_claims(self.operations.as_ref(), || {
            self.custody.get().and_then(LifecycleRouting::scope)
        })
        .await
    }

    pub(super) async fn take_over_lifecycle(
        &self,
        claim: &LifecycleTakeover,
    ) -> Result<Option<crate::store::LifecycleRecord>, StoreError> {
        let LifecycleRoutingEffect::Scoped(custody) = lifecycle_routing_effect(self.custody.get()) else {
            return Ok(None);
        };
        ops::take_over_lifecycle(
            self.operations.as_ref(),
            custody.scope(),
            claim,
            &custody.member,
        )
        .await
    }
}

impl LifecycleRouting {
    fn scope(&self) -> Option<LifecycleScope> {
        self.routing
            .lifecycle_scope()
            .map(|(placement, live_members)| LifecycleScope {
                placement,
                live_members,
            })
    }
}

impl LifecyclePlacement for ShardView {
    fn assigned_buckets(&self) -> &[u16] {
        self.my_assigned_buckets()
    }

    fn is_rank_zero(&self) -> bool {
        ShardView::is_rank_zero(self)
    }
}

impl LifecycleTakeoverClaim for LifecycleTakeover {
    fn shard_and_holder(&self) -> (Option<u16>, &str) {
        (self.shard_id, &self.holder)
    }
}

#[async_trait::async_trait]
impl LifecycleCustodyStore for MongoAgentLifecycleStore {
    type Claim = LifecycleTakeover;
    type Record = crate::store::LifecycleRecord;

    async fn discover_lost_claims(
        &self,
        live_members: Vec<String>,
        buckets: &[u16],
        include_unsharded: bool,
    ) -> Result<Vec<Self::Claim>, StoreError> {
        MongoAgentLifecycleStore::discover_lost_claims(
            self,
            live_members,
            buckets,
            include_unsharded,
        )
        .await
    }

    async fn take_over_verified_lifecycle(
        &self,
        claim: &Self::Claim,
        successor: &str,
    ) -> Result<Option<Self::Record>, StoreError> {
        MongoAgentLifecycleStore::take_over_verified_lifecycle(self, claim, successor).await
    }
}
