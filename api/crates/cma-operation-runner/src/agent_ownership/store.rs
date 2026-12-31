//! Majority-backed membership and permanent, monotonically fenced owner rows.

use super::{
    acquisition_ops::owner_write_matched,
    acquisition_rules::placement_is_stored,
    failure_record, member_admission as admission,
    member_store_rules::{member_change, MemberChange},
    records,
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
mod settlement;
mod startup;

pub use fence::{fence_write_error, known_aborted, FenceError, ObservedFenceError};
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
    // formal: no decision — Copy the handles of the store.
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
    // formal: no decision — Borrow the admission gate if one is configured.
    pub fn member_admission(&self) -> Option<&MemberAdmission> {
        self.admission.as_deref()
    }

    // formal: core — Ask whether a write to this member waits for a permit. | member admission | The gate holds the admitted name. | agent_ownership::member_turns::member_needs_permit
    pub fn uses_member_admission(&self, member: &str) -> bool {
        admission::uses_admission(self.member_admission(), member)
    }

    // formal: core — Ask whether the member is this process's own admitted member. | member admission | The gate holds the admitted name. | agent_ownership::member_turns::member_is_local
    pub fn local_effect(&self, member: &str) -> bool {
        admission::is_local_member(self.member_admission(), member)
    }

    /// The name under which this process admits its own member writes.
    // formal: no decision — Borrow the name under which this process admits its own writes.
    pub fn admitted_member(&self) -> Option<&str> {
        self.member_admission().map(MemberAdmission::member)
    }

    // formal: core — Wait for the permit of one member if the write needs one. | tokio timeout | The gate waits on its own queue. | agent_ownership::member_turns::member_needs_permit
    pub async fn admit_member_write(
        &self,
        member: &str,
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Option<MemberPermit>, Elapsed> {
        admission::admit_write(self.member_admission(), member, deadline, operation).await
    }

    // formal: core — Wait for the permits of the members if a write needs them. | tokio timeout | The gate waits on its own queues. | agent_ownership::member_turns::member_needs_permit
    pub async fn admit_member_writes(
        &self,
        members: &[&str],
        deadline: Instant,
        operation: &'static str,
    ) -> Result<Vec<MemberPermit>, Elapsed> {
        admission::admit_writes(self.member_admission(), members, deadline, operation).await
    }
}

impl<S: OwnershipSession> MongoAgentOwnership<S> {
    // formal: core — Withdraw a draining member and renew any other one. | tokio clock | The store deadline bounds the heartbeat. | agent_ownership::member_store_rules::member_change
    async fn heartbeat_or_drain(
        &self,
        instance_id: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError> {
        match member_change(draining) {
            MemberChange::Withdraw => self.drain_member(instance_id).await,
            MemberChange::Renew => {
                let until = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
                self.heartbeat_until(instance_id, until)
                    .await
                    .map_err(HeartbeatError::into_ownership_error)
            }
        }
    }

    // formal: core — Require the live member and the exact owner. | MongoDB driver | The driver supplies the row. | agent_ownership::acquisition_ops::owner_write_matched
    async fn check_owner(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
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
        let member = owner_write_matched(member.map_or(0, |_| 1));
        let owner = owner_write_matched(owner.map_or(0, |_| 1));
        if member && owner {
            Ok(())
        } else {
            Err(OwnershipError::Stale)
        }
    }

    // formal: core — Read the sandbox of an Agent and require its recorded parent and shard. | MongoDB driver | The driver supplies the row. | agent_ownership::acquisition_rules::placement_is_stored
    async fn stored_placement(
        &self,
        agent_id: &AgentId,
    ) -> Result<AgentPlacementTarget, OwnershipError> {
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
        let recorded = record.get_str("sandbox_id").map_err(invalid)?;
        let expected = i64::from(sandbox_shard_id(parent));
        if !placement_is_stored(parent, recorded, shard, expected) {
            return Err(OwnershipError::Stale);
        }
        Ok(AgentPlacementTarget {
            agent_id: agent_id.clone(),
            sandbox_id: SandboxId(parent.into()),
        })
    }

    /// A challenge of this process's own member shares its write with the others.
    // formal: core — Share the write of the local member and renew any other owner alone. | member admission | The gate holds the admitted name. | agent_ownership::member_turns::member_is_local
    async fn renew_challenge(
        &self,
        token: OwnershipToken,
        until: Instant,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let local = self.local_effect(&token.instance_id);
        match self.member_admission() {
            Some(admission) if local => admission.challenges().renew(self, token, until).await,
            _ => self.renew_owner_until(&token, Some(until)).await,
        }
    }
}

impl<S: OwnershipSession> ParentPlacement for MongoAgentOwnership<S> {
    // formal: no decision — Ask the program's placement for the preferred member.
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
    // formal: no decision — Return the setting.
    fn receiver_diagnostics_enabled(&self) -> bool {
        self.receiver_diagnostics_enabled
    }

    // formal: blocked — Await register_member in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.register_member(member).await
    }

    // formal: blocked — Await heartbeat_or_drain in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn heartbeat(
        &self,
        instance_id: &str,
        draining: bool,
    ) -> Result<Membership, OwnershipError> {
        self.heartbeat_or_drain(instance_id, draining).await
    }

    // formal: blocked — Await heartbeat_sample_until and drop its sample time in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn heartbeat_until(
        &self,
        instance_id: &str,
        until: Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.heartbeat_sample_until(instance_id, until)
            .await
            .map(|(_, membership)| membership)
    }

    // formal: blocked — Await heartbeat_with_readback with one cutoff in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn heartbeat_sample_until(
        &self,
        instance_id: &str,
        until: Instant,
    ) -> Result<(Instant, Membership), HeartbeatError> {
        self.heartbeat_with_readback(instance_id, until, until)
            .await
    }

    // formal: blocked — Await bounded_heartbeat on the heartbeat client, or on the store's own client, in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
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

    // formal: blocked — Await current_membership in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.current_membership().await
    }

    // formal: blocked — Await inspect_member_expiry in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn member_expiry_confirmed(&self, instance_id: &str) -> Result<bool, OwnershipError> {
        self.inspect_member_expiry(instance_id).await
    }

    // formal: blocked — Await the read of live owner rows and decode its row in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.owners
            .find_one(doc! {
                "_id": id.as_str(), "instance_id": {"$type": "string"},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(|row| records::owner_from(row, S::require_version))
            .transpose()
    }

    // formal: blocked — Await read_reconciliation_owners in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        records::read_reconciliation_owners(&self.owners, ids, S::require_version).await
    }

    // formal: blocked — Await the read of the permanent owner row in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.owners
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {"_id": 1})
            .await
            .map(|row| row.is_some())
            .map_err(unavailable)
    }

    // formal: blocked — Await stored_placement, then acquire_owner in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn acquire(
        &self,
        agent_id: &AgentId,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let target = self.stored_placement(agent_id).await?;
        self.acquire_owner(&target, instance_id, self).await
    }

    // formal: blocked — Await stored_placement in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn placement_target(
        &self,
        agent_id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        self.stored_placement(agent_id).await.map(Some)
    }

    // formal: blocked — Await acquire_owner in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance_id: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.acquire_owner(target, instance_id, self).await
    }

    // formal: no decision — Return this store as the placement.
    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        Some(self)
    }

    // formal: blocked — Await reconcile_owner_acquisition in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn reconcile_acquisition(
        &self,
        agent_id: &AgentId,
        instance_id: &str,
    ) -> Result<Option<OwnershipToken>, OwnershipError> {
        self.reconcile_owner_acquisition(agent_id, instance_id)
            .await
    }

    // formal: blocked — Await renew_for_custody and refuse a renewal without a permit in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.renew_for_custody(token)
            .await?
            .ok_or_else(|| unavailable("renewal admission deadline exceeded"))
    }

    // formal: blocked — Await renew_owner_until in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn renew_for_custody(
        &self,
        token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.renew_owner_until(token, None).await
    }

    // formal: blocked — Await renew_challenge in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    fn challenge_renewal(
        self: Arc<Self>,
        token: &OwnershipToken,
        until: Instant,
    ) -> Option<ChallengeRenewal> {
        let token = token.clone();
        Some(Box::pin(
            async move { self.renew_challenge(token, until).await },
        ))
    }

    // formal: no decision — Return true.
    fn supports_batch_renewal(&self) -> bool {
        true
    }

    // formal: blocked — Await renew_owner_batch in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn renew_batch(&self, tokens: &[OwnershipToken]) -> Result<RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens, None).await
    }

    // formal: blocked — Await renew_owner_batch until the caller's cutoff in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn renew_batch_until(
        &self,
        tokens: &[OwnershipToken],
        until: Instant,
    ) -> Result<RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens, Some(until)).await
    }

    // formal: no decision — Return true.
    fn supports_batch_observation(&self) -> bool {
        true
    }

    // formal: blocked — Await observe_batch in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn observe_renewal_batch(
        &self,
        tokens: &[OwnershipToken],
    ) -> Result<Vec<OwnershipLease>, OwnershipError> {
        self.observe_batch(tokens).await
    }

    // formal: blocked — Await renew_observed_lifecycle_leases in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn renew_lifecycle_leases(
        &self,
        member: &str,
        claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        self.renew_observed_lifecycle_leases(member, claims).await
    }

    // formal: blocked — Await release_owner in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.release_owner(token).await
    }

    // formal: blocked — Await check_owner in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.check_owner(token).await
    }

    // formal: blocked — Await both remaining times and return the shorter one in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
    async fn live_lease_remaining_ms(&self, token: &OwnershipToken) -> Result<u64, OwnershipError> {
        let member = membership::stored_remaining_ms(
            &self.members,
            doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            },
        )
        .await?;
        let owner = membership::stored_remaining_ms(&self.owners, token_filter(token)?).await?;
        Ok(member.min(owner))
    }

    // formal: blocked — Await record_failure in the boxed future of the store trait. | store_forwards::an_unreachable_database_is_never_an_answer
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
