//! Majority-backed membership and permanent, monotonically fenced owner rows.

use super::{
    failure_record, member_admission as admission, records,
    records::{invalid, token_filter, unavailable},
    renewal_diagnostics, ChallengeRenewal, HeartbeatError, LifecycleLeaseClaim, LifecycleResource,
    Member, Membership, OwnershipError, OwnershipFailure, OwnershipLease, OwnershipStore,
    OwnershipToken, ParentPlacement, ReconciliationOwner, RenewalBatch, DEFAULT_LEASE_MS,
    MEMBER_LEASE_MS, PROTOCOL_VERSION, STORE_DEADLINE_MS,
};
use admission::{MemberAdmission, MemberPermit};
use cma_kit_mongo::{
    majority_collection,
    retry::contention_backoff,
    transactions::{driver_code, is_duplicate_key, is_transient, CommitResolution},
};
use cma_sandbox_domain::placement::AgentPlacementTarget;
use cma_types::{operation_keys::sandbox_shard_id, AgentId, SandboxId};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection, Database,
};
use std::{marker::PhantomData, sync::Arc, time::Duration};
use tokio::time::{error::Elapsed, Instant};

mod acquisition;
mod fence;
mod lifecycle_renewal;
mod membership;
mod port;
mod renewal_batch;
mod startup;

pub use fence::{fence_write_error, known_aborted, FenceError, ObservedFenceError};
pub use membership::lifecycle_collection_name;
pub use port::{FenceRefusal, MemberWrite, OwnershipSession};
pub use renewal_batch::resolve_batch_commit;
pub use startup::active_member;

pub const MEMBERS: &str = "cma_agent_manager_members";
pub const OWNERS: &str = "cma_agent_manager_owners";

/// The ownership rows of one database. `S` is the program's guarded session.
pub struct MongoAgentOwnership<S> {
    pub client: Client,
    pub heartbeat_client: Option<Client>,
    pub database: Database,
    pub members: Collection<Document>,
    pub owners: Collection<Document>,
    pub receiver_diagnostics_enabled: bool,
    pub startup_document_containment: bool,
    pub admission: Option<Arc<MemberAdmission>>,
    session: PhantomData<fn() -> S>,
}

impl<S> Clone for MongoAgentOwnership<S> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            heartbeat_client: self.heartbeat_client.clone(),
            database: self.database.clone(),
            members: self.members.clone(),
            owners: self.owners.clone(),
            receiver_diagnostics_enabled: self.receiver_diagnostics_enabled,
            startup_document_containment: self.startup_document_containment,
            admission: self.admission.clone(),
            session: PhantomData,
        }
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    pub fn member_admission(&self) -> Option<&MemberAdmission> {
        self.admission.as_deref()
    }

    pub fn uses_member_admission(&self, member: &str) -> bool {
        admission::uses_admission(self.member_admission(), member)
    }

    pub fn local_effect(&self, member: &str) -> bool {
        admission::is_local_member(self.member_admission(), member)
    }

    pub async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, Elapsed> {
        admission::admit_write(self.member_admission(), member, deadline, operation).await
    }

    pub async fn admit_member_writes(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, Elapsed> {
        admission::admit_writes(self.member_admission(), members, deadline, operation).await
    }

    fn member_from(row: &Document) -> Result<Member, OwnershipError> {
        records::member_from(row, S::require_version)
    }

    fn owner_from(row: &Document) -> Result<OwnershipLease, OwnershipError> {
        records::owner_from(row, S::require_version)
    }
}

impl<S: OwnershipSession> ParentPlacement for MongoAgentOwnership<S> {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        S::preferred_member(parent, membership)
    }
}

#[async_trait::async_trait]
impl<S: OwnershipSession> OwnershipStore for MongoAgentOwnership<S> {
    fn receiver_diagnostics_enabled(&self) -> bool {
        self.receiver_diagnostics_enabled
    }

    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.register_member(member).await
    }

    async fn heartbeat(
        &self,
        instance_id: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError> {
        if !draining {
            return self
                .heartbeat_until(
                    instance_id,
                    Instant::now() + Duration::from_millis(STORE_DEADLINE_MS),
                )
                .await
                .map_err(HeartbeatError::into_ownership_error);
        }
        self.drain_member(instance_id).await
    }

    async fn heartbeat_until(
        &self,
        instance_id: &str,
        until: Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.heartbeat_sample_until(instance_id, until)
            .await
            .map(|(_, membership)| membership)
    }

    async fn heartbeat_sample_until(
        &self,
        instance_id: &str,
        until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        self.heartbeat_with_readback(instance_id, until, until)
            .await
    }

    async fn heartbeat_with_readback(
        &self,
        instance_id: &str,
        write_until: Instant,
        read_until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        let store = self
            .heartbeat_client
            .as_ref()
            .map(|client| self.with_client(client));
        store
            .as_ref()
            .unwrap_or(self)
            .bounded_heartbeat(instance_id, write_until.min(read_until), read_until)
            .await
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.current_membership().await
    }

    async fn member_expiry_confirmed(&self, instance_id: &str) -> Result<bool, OwnershipError> {
        self.inspect_member_expiry(instance_id).await
    }

    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.owners
            .find_one(doc! {
                "_id": id.as_str(), "instance_id": {"$type": "string"},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(Self::owner_from)
            .transpose()
    }

    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        records::read_reconciliation_owners(&self.owners, ids, S::require_version).await
    }

    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.owners
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {"_id": 1})
            .await
            .map(|row| row.is_some())
            .map_err(unavailable)
    }

    async fn acquire(
        &self,
        agent_id: &AgentId,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let target = self
            .placement_target(agent_id)
            .await?
            .ok_or(OwnershipError::Stale)?;
        self.acquire_target(&target, instance_id).await
    }

    async fn placement_target(
        &self,
        agent_id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        let row = self
            .database
            .collection::<Document>(S::TABLES.agent)
            .find_one(doc! {"_id": agent_id.as_str()})
            .projection(doc! {"sandbox_id": 1, "record.sandbox_id": 1, "shard_id": 1})
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::Stale)?;
        let parent = row.get_str("sandbox_id").map_err(invalid)?;
        let record = row.get_document("record").map_err(invalid)?;
        let shard = row
            .get_i64("shard_id")
            .or_else(|_| row.get_i32("shard_id").map(i64::from))
            .map_err(invalid)?;
        if parent.is_empty()
            || record.get_str("sandbox_id").map_err(invalid)? != parent
            || i64::from(sandbox_shard_id(parent)) != shard
        {
            return Err(OwnershipError::Stale);
        }
        Ok(Some(AgentPlacementTarget {
            agent_id: agent_id.clone(),
            sandbox_id: SandboxId(parent.into()),
        }))
    }

    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.acquire_owner(target, instance_id, self).await
    }

    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        Some(self)
    }

    async fn reconcile_acquisition(
        &self,
        agent_id: &AgentId,
        instance_id: &str,
    ) -> Result<Option<OwnershipToken>, OwnershipError> {
        self.reconcile_owner_acquisition(agent_id, instance_id)
            .await
    }

    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.renew_for_custody(token)
            .await?
            .ok_or_else(|| unavailable("renewal admission deadline exceeded"))
    }

    async fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.renew_owner_until(token, None).await
    }

    fn challenge_renewal(
        self: Arc<Self>,
        token: &OwnershipToken,
        until: Instant,
    ) -> Option<ChallengeRenewal> {
        let token = token.clone();
        Some(Box::pin(async move {
            if let Some(admission) = self
                .admission
                .as_ref()
                .filter(|_| self.local_effect(&token.instance_id))
            {
                return admission.challenges().renew(&*self, token, until).await;
            }
            self.renew_owner_until(&token, Some(until)).await
        }))
    }

    fn supports_batch_renewal(&self) -> bool {
        true
    }

    async fn renew_batch(&self, tokens: &[OwnershipToken]) -> Result<RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens, None).await
    }

    async fn renew_batch_until(
        &self,
        tokens: &[OwnershipToken],
        until: Instant,
    ) -> Result<RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens, Some(until)).await
    }

    fn supports_batch_observation(&self) -> bool {
        true
    }

    async fn observe_renewal_batch(
        &self,
        tokens: &[OwnershipToken],
    ) -> Result<Vec<OwnershipLease>, OwnershipError> {
        self.observe_batch(tokens).await
    }

    async fn renew_lifecycle_leases(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        self.renew_observed_lifecycle_leases(member, claims).await
    }

    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.release_owner(token).await
    }

    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        let owner_filter = token_filter(token)?;
        let member_filter = doc! {
            "_id": &token.instance_id, "draining": false,
            "protocol": i64::from(PROTOCOL_VERSION),
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        };
        let (member, owner) = tokio::try_join!(
            async { self.members.find_one(member_filter).await },
            async { self.owners.find_one(owner_filter).await },
        )
        .map_err(unavailable)?;
        member.and(owner).ok_or(OwnershipError::Stale)?;
        Ok(())
    }

    async fn live_lease_remaining_ms(&self, token: &OwnershipToken) -> Result<u64, OwnershipError> {
        let member = membership::live_remaining_ms(
            &self.members,
            doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            },
        )
        .await?;
        let owner = membership::live_remaining_ms(&self.owners, token_filter(token)?).await?;
        Ok(member.min(owner))
    }

    async fn record_receiver_failure(
        &self,
        token: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        failure_record::record_failure(
            &self.owners,
            self.member_admission(),
            self.receiver_diagnostics_enabled,
            token,
            failure,
        )
        .await
    }
}
