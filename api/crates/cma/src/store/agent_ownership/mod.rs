//! Majority-backed membership and permanent, monotonically fenced owner rows.

pub(crate) use cma_operation_runner::agent_ownership::member_admission as admission;
use cma_operation_runner::agent_ownership::{failure_record, records, renewal_diagnostics};
use futures_util::TryStreamExt;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, HeartbeatError, LifecycleLeaseClaim, LifecycleResource, Member,
    Membership, OwnershipError, OwnershipFailure, OwnershipLease, OwnershipStore, OwnershipToken,
    ParentPlacement, ReconciliationOwner, DEFAULT_LEASE_MS, MEMBER_LEASE_MS, PROTOCOL_VERSION,
};
use layer2_core::sandbox::agent_io::InterruptBindReject;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{sandbox_shard_id, AgentId, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{Client, ClientSession, Collection, Database};

use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
};

mod acquisition;
mod binding_diagnostics;
mod effects;
pub(in crate::store) use effects::{CapturedFenceError, WORK_EPOCH};
use cma_operation_runner::agent_ownership::incarnation;
pub(super) use incarnation::terminated_incarnation_filter;
mod lifecycle_renewal;
mod membership;
mod renewal_batch;
mod startup;
mod work_discovery;
use records::token_filter;
pub(crate) use startup::active_member;

pub(in crate::store) const MEMBERS: &str = "cma_agent_manager_members";
pub(super) const OWNERS: &str = "cma_agent_manager_owners";
#[derive(Clone)]
pub(crate) struct MongoAgentOwnership {
    client: Client,
    heartbeat_client: Option<Client>,
    database: Database,
    members: Collection<Document>,
    owners: Collection<Document>,
    receiver_diagnostics_enabled: bool,
    startup_document_containment: bool,
    admission: Option<std::sync::Arc<admission::MemberAdmission>>,
}

/// Preserve driver labels until the owning transaction decides whether it can retry.
pub(crate) enum FenceError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

pub(in crate::store) enum ObservedFenceError {
    Read(mongodb::error::Error),
    Fence(FenceError),
}

impl From<FenceError> for ObservedFenceError {
    fn from(error: FenceError) -> Self {
        Self::Fence(error)
    }
}

impl ObservedFenceError {
    pub(in crate::store) fn into_fence_error(self) -> FenceError {
        match self {
            Self::Read(error) => FenceError::Driver(error),
            Self::Fence(error) => error,
        }
    }
}

impl FenceError {
    /// Callers without their own bounded retry keep the historical classification.
    pub(in crate::store) fn into_store(self) -> SandboxStoreError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => fence_write_error(error),
        }
    }
}

impl MongoAgentOwnership {
    pub(crate) fn member_admission(&self) -> Option<&admission::MemberAdmission> {
        self.admission.as_deref()
    }

    pub(crate) fn uses_member_admission(&self, member: &str) -> bool {
        admission::uses_admission(self.member_admission(), member)
    }

    pub(super) fn local_effect(&self, member: &str) -> bool {
        admission::is_local_member(self.member_admission(), member)
    }

    pub(crate) async fn admit_member_write(
        &self,
        member: &str,
        deadline: tokio::time::Instant,
        operation: &'static str,
    ) -> Result<Option<admission::MemberPermit>, tokio::time::error::Elapsed> {
        admission::admit_write(self.member_admission(), member, deadline, operation).await
    }

    pub(crate) async fn admit_member_writes(
        &self,
        members: &[&str],
        deadline: tokio::time::Instant,
        operation: &'static str,
    ) -> Result<Vec<admission::MemberPermit>, tokio::time::error::Elapsed> {
        admission::admit_writes(self.member_admission(), members, deadline, operation).await
    }

    /// The driver aborts a dropped session only after its transaction's first
    /// command has returned. A caller cancelled while a first-command write is
    /// in flight would leave that write's locks on the server until the session
    /// is reused or the transaction lifetime expires (#3189). On the member row
    /// that would block every effect fence of this instance. Reading first
    /// strands at most a lock-free snapshot; the driver aborts any later drop.
    pub(super) async fn open_with_read(
        &self,
        instance: &str,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<()> {
        self.members
            .find_one(doc! {"_id": instance})
            .projection(doc! {"_id": 1})
            .session(session)
            .await
            .map(|_| ())
    }

    /// A write in the effect's own transaction creates a conflict with takeover.
    /// A preceding read, even a majority read, would leave a TOCTOU gap.
    #[cfg(test)]
    pub(crate) async fn fence_transaction(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fence_transaction_typed(token, session)
            .await
            .map_err(FenceError::into_store)
    }

    /// Fence the exact owner in the caller's effect transaction so takeover conflicts with publication.
    pub(crate) async fn fence_transaction_typed(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        self.fence_transaction_observed(std::slice::from_ref(token), session)
            .await
            .map_err(ObservedFenceError::into_fence_error)
    }

    pub(super) async fn fence_transaction_observed(
        &self,
        tokens: &[OwnershipToken],
        session: &mut ClientSession,
    ) -> Result<(), ObservedFenceError> {
        let token = tokens
            .first()
            .ok_or(FenceError::Domain(SandboxStoreError::Conflict))?;
        let write_error = |phase, error: mongodb::error::Error| {
            if matches!(error.kind.as_ref(),
                mongodb::error::ErrorKind::Command(command) if command.code == 112)
                || matches!(error.kind.as_ref(),
                    mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write)) if write.code == 112)
            {
                tracing::warn!(agent_id = %token.agent_id, owner_epoch = token.epoch, phase,
                    driver_code = 112, "Agent ownership fence write conflict");
            }
            FenceError::Driver(error)
        };
        let target = token.instance_id.as_str();
        let live = doc! {
            "_id": target, "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        };
        let current = if self.local_effect(target) {
            // The first operation is still read-only. Withdrawal writes each
            // owner in the closing transaction, conflicting with the CAS below.
            self.members
                .find_one(live)
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await
                .map_err(ObservedFenceError::Read)?
                .is_some()
        } else {
            // A remote member may still be using the earlier drain protocol.
            self.open_with_read(target, session)
                .await
                .map_err(ObservedFenceError::Read)?;
            let operation = admission::PUBLISH_CONNECTION_DEADLINE
                .try_with(|_| "publish_connection")
                .unwrap_or("agent_effect");
            if self.uses_member_admission(target)
                && !super::transaction_terminal::session_is_admitted_for(session.id(), target)
            {
                tracing::error!(target: "cma_member_write", agent_id = %token.agent_id,
                    target_member = %target, owner_epoch = token.epoch, operation,
                    "Unadmitted manager member fence write");
            }
            let trace = super::member_write_diagnostics::MemberWrite::start(
                operation,
                target,
                None,
                Some(token),
                Some(session.id()),
            );
            trace
                .observe(
                    self.members
                        .update_one(live, doc! {"$inc": {"effect_revision": 1_i64}})
                        .session(&mut *session),
                )
                .await
                .map_err(|error| write_error("manager_member", error))?
                .matched_count
                == 1
        };
        if !current {
            InterruptBindReject::ManagerMember.record();
            return Err(FenceError::Domain(SandboxStoreError::Conflict).into());
        }
        let update = doc! {"$inc": {"effect_revision": 1_i64}};
        let invalid = |_| FenceError::Domain(SandboxStoreError::Conflict);
        let result = if tokens.len() == 1 {
            self.owners
                .update_one(token_filter(token).map_err(invalid)?, update)
                .session(&mut *session)
                .await
        } else {
            self.owners
                .update_many(
                    renewal_batch::owner_filter(tokens).map_err(invalid)?,
                    update,
                )
                .session(&mut *session)
                .await
        }
        .map_err(|error| write_error("agent_owner", error))?;
        if result.matched_count == tokens.len() as u64 {
            Ok(())
        } else {
            InterruptBindReject::AgentOwner.record();
            Err(FenceError::Domain(SandboxStoreError::Conflict).into())
        }
    }
}

impl ParentPlacement for MongoAgentOwnership {
    fn preferred_member<'a>(
        &self,
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        crate::agent_manager::shard_router::preferred_member(parent, membership)
    }
}

#[async_trait::async_trait]
impl OwnershipStore for MongoAgentOwnership {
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
                    tokio::time::Instant::now()
                        + std::time::Duration::from_millis(
                            layer2_core::agent_ownership::STORE_DEADLINE_MS,
                        ),
                )
                .await
                .map_err(HeartbeatError::into_ownership_error);
        }
        self.drain_member(instance_id).await
    }

    async fn heartbeat_until(
        &self,
        instance_id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.heartbeat_sample_until(instance_id, until)
            .await
            .map(|(_, membership)| membership)
    }

    async fn heartbeat_sample_until(
        &self,
        instance_id: &str,
        until: tokio::time::Instant,
    ) -> Result<(tokio::time::Instant, Membership), HeartbeatError> {
        self.heartbeat_with_readback(instance_id, until, until)
            .await
    }

    async fn heartbeat_with_readback(
        &self,
        instance_id: &str,
        write_until: tokio::time::Instant,
        read_until: tokio::time::Instant,
    ) -> Result<(tokio::time::Instant, Membership), HeartbeatError> {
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
            .map(owner_from)
            .transpose()
    }

    async fn reconciliation_owners(
        &self,
        ids: &[&AgentId],
    ) -> Result<Vec<ReconciliationOwner>, OwnershipError> {
        records::read_reconciliation_owners(&self.owners, ids, super::sandbox_mongo::require_version).await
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
            .collection::<Document>(super::sandbox_mongo::AGENTS)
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
        self: std::sync::Arc<Self>,
        token: &OwnershipToken,
        until: tokio::time::Instant,
    ) -> Option<layer2_core::agent_ownership::ChallengeRenewal> {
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

    async fn renew_batch(
        &self,
        tokens: &[OwnershipToken],
    ) -> Result<layer2_core::agent_ownership::RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens, None).await
    }

    async fn renew_batch_until(
        &self,
        tokens: &[OwnershipToken],
        until: tokio::time::Instant,
    ) -> Result<layer2_core::agent_ownership::RenewalBatch, OwnershipError> {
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

pub(super) fn member_from(row: &Document) -> Result<Member, OwnershipError> {
    records::member_from(row, super::sandbox_mongo::require_version)
}

pub(super) fn owner_from(row: &Document) -> Result<OwnershipLease, OwnershipError> {
    records::owner_from(row, super::sandbox_mongo::require_version)
}

fn unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}

fn invalid(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Invalid(error.to_string())
}

#[cfg(test)]
mod mongo_failure_containment_tests;
#[cfg(test)]
pub(crate) mod mongo_renewal_faults;
#[cfg(test)]
mod mongo_tests;

// This only classifies writes inside an uncommitted effect transaction. A
// transient transaction error proves abort; commit uncertainty never does.
fn fence_write_error(error: mongodb::error::Error) -> SandboxStoreError {
    if known_aborted(&error) {
        SandboxStoreError::Conflict
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}

// An unknown commit label always wins over a transient-abort label.
fn known_aborted(error: &mongodb::error::Error) -> bool {
    is_transient(error) && !error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)
}

#[cfg(test)]
pub(crate) mod command_test_support;
#[cfg(test)]
mod fence_error_tests;
