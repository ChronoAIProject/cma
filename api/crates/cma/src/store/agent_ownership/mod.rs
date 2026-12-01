//! Majority-backed membership and permanent, monotonically fenced owner rows.

use futures_util::TryStreamExt;
use layer2_core::agent_ownership::{
    AgentPlacementTarget, LifecycleLeaseClaim, LifecycleResource, Member, Membership,
    OwnershipError, OwnershipFailure, OwnershipLease, OwnershipStore, OwnershipToken,
    ParentPlacement, ReconciliationOwner, DEFAULT_LEASE_MS, PROTOCOL_VERSION,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{sandbox_shard_id, AgentId, SandboxId};
use mongodb::bson::{doc, Document};
use mongodb::{Client, ClientSession, Collection, Database};

use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
};

mod acquisition;
pub(super) mod admission;
mod binding_diagnostics;
mod effects;
mod failure;
mod membership;
mod records;
mod renewal_batch;
mod renewal_diagnostics;
mod startup;
mod work_discovery;
pub(super) use records::member_from;
use records::{owner_from, token_filter};

pub(super) const MEMBERS: &str = "cma_agent_manager_members";
pub(super) const OWNERS: &str = "cma_agent_manager_owners";

#[derive(Clone)]
pub(crate) struct MongoAgentOwnership {
    client: Client,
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
        self.fence_transaction_observed(token, session)
            .await
            .map_err(ObservedFenceError::into_fence_error)
    }

    pub(super) async fn fence_transaction_observed(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), ObservedFenceError> {
        self.open_with_read(&token.instance_id, session)
            .await
            .map_err(ObservedFenceError::Read)?;
        self.fence_transaction_writes(token, session)
            .await
            .map_err(ObservedFenceError::Fence)
    }

    async fn fence_transaction_writes(
        &self,
        token: &OwnershipToken,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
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
        let operation = if admission::PUBLISH_CONNECTION_DEADLINE
            .try_with(|_| ())
            .is_ok()
        {
            "publish_connection"
        } else {
            "agent_effect"
        };
        let trace = super::member_write_diagnostics::MemberWrite::start(
            operation,
            &token.instance_id,
            None,
            Some(token),
            Some(session.id()),
        );
        let member = trace
            .observe(
                self.members
                    .update_one(
                        doc! {
                            "_id": &token.instance_id, "draining": false,
                            "protocol": i64::from(PROTOCOL_VERSION),
                            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                        },
                        doc! {"$inc": {"effect_revision": 1_i64}},
                    )
                    .session(&mut *session),
            )
            .await
            .map_err(|error| write_error("manager_member", error))?;
        if member.matched_count != 1 {
            return Err(FenceError::Domain(SandboxStoreError::Conflict));
        }
        let matched = self
            .owners
            .update_one(
                token_filter(token).map_err(|_| FenceError::Domain(SandboxStoreError::Conflict))?,
                doc! {"$inc": {"effect_revision": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(|error| write_error("agent_owner", error))?
            .matched_count;
        if matched == 1 {
            Ok(())
        } else {
            Err(FenceError::Domain(SandboxStoreError::Conflict))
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
        if !draining && self.uses_member_admission(instance_id) {
            return self
                .heartbeat_until(
                    instance_id,
                    tokio::time::Instant::now()
                        + std::time::Duration::from_millis(
                            layer2_core::agent_ownership::STORE_DEADLINE_MS,
                        ),
                )
                .await;
        }
        self.heartbeat_member(instance_id, draining).await
    }

    async fn heartbeat_until(
        &self,
        instance_id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, OwnershipError> {
        if self.uses_member_admission(instance_id) {
            return self.admitted_heartbeat(instance_id, until).await;
        }
        self.heartbeat_member(instance_id, false).await
    }

    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.current_membership().await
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
        let ids: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
        let mut rows = self
            .owners
            .aggregate([
                doc! {"$match": {
                    "_id": {"$in": &ids}, "instance_id": {"$type": "string"},
                    "expires_at": {"$type": "date"},
                    "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                }},
                doc! {"$project": {
                    "document_schema_version": 1, "instance_id": 1, "epoch": 1, "protocol": 1,
                    "expires_at": 1, "remaining_ms": {"$subtract": ["$expires_at", "$$NOW"]},
                }},
            ])
            .batch_size(ids.len() as u32 + 1)
            .await
            .map_err(unavailable)?;
        let mut owners = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            let (Ok(lease), Some(remaining_ms)) = (
                owner_from(&row),
                row.get_i64("remaining_ms")
                    .ok()
                    .and_then(|millis| u64::try_from(millis).ok()),
            ) else {
                continue;
            };
            owners.push(ReconciliationOwner {
                token: lease.token,
                remaining_ms,
            });
        }
        Ok(owners)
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
        self.renew_owner(token).await
    }

    fn supports_batch_renewal(&self) -> bool {
        true
    }

    async fn renew_batch(
        &self,
        tokens: &[OwnershipToken],
    ) -> Result<layer2_core::agent_ownership::RenewalBatch, OwnershipError> {
        self.renew_owner_batch(tokens).await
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
        self.members
            .find_one(doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::Stale)?;
        self.owners
            .find_one(token_filter(token)?)
            .await
            .map_err(unavailable)?
            .ok_or(OwnershipError::Stale)?;
        Ok(())
    }

    async fn live_lease_remaining_ms(&self, token: &OwnershipToken) -> Result<u64, OwnershipError> {
        let member = live_remaining_ms(
            &self.members,
            doc! {
                "_id": &token.instance_id, "draining": false,
                "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            },
        )
        .await?;
        let owner = live_remaining_ms(&self.owners, token_filter(token)?).await?;
        Ok(member.min(owner))
    }

    async fn record_receiver_failure(
        &self,
        token: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        self.record_failure(token, failure).await
    }
}

async fn live_remaining_ms(
    collection: &Collection<Document>,
    filter: Document,
) -> Result<u64, OwnershipError> {
    let row = collection
        .find_one(filter)
        .projection(doc! {
            "_id": 0, "remaining_ms": {"$subtract": ["$expires_at", "$$NOW"]},
        })
        .await
        .map_err(unavailable)?
        .ok_or(OwnershipError::Stale)?;
    u64::try_from(row.get_i64("remaining_ms").map_err(invalid)?)
        .ok()
        .filter(|remaining| *remaining > 0)
        .ok_or(OwnershipError::Stale)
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

#[cfg(test)]
mod lifecycle_renewal_tests {
    use super::{membership::lifecycle_renewal_sets, *};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    #[test]
    fn lifecycle_batch_preserves_incumbent_fence_and_absolute_deadline() {
        let mut lease = ActiveOpLease::successor(
            None,
            "admission".into(),
            MajorOpKind::StopAgent,
            "member".into(),
            0,
        )
        .unwrap();
        lease.deadline_at_ms = 5_300;
        let claim = LifecycleLeaseClaim {
            resource: LifecycleResource::Agent,
            resource_id: "agent".into(),
            status: "stopping".into(),
            lease,
        };
        let claims = [claim.clone()];
        let groups = lifecycle_renewal_sets("member", &claims, 2_000).unwrap();
        let renewed = &groups[&LifecycleResource::Agent][0].1.lease;
        let key =
            |lease: &ActiveOpLease| lease.effect_keys("agent").supervisor_operation_key("close");
        let mut expected = claim.lease.clone();
        expected.lease_until_ms = 5_300;
        assert_eq!(renewed, &expected);
        assert_eq!(key(renewed), key(&claim.lease));
        assert!(lifecycle_renewal_sets("other", &claims, 2_000).is_err());
        assert!(lifecycle_renewal_sets("member", &claims, 5_000)
            .unwrap()
            .is_empty());
    }
}
