//! Scoped Workspace discovery and acquisition.

use super::*;
use crate::store::sandbox_mongo::{commit_transaction, signed, start_transaction, CommitOutcome};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_publication::workspace::guard_error;
use crate::store::workspace_admission::{
    commit::{operation_binding_matches, workspace_operation_lease},
    ApplyError,
};
use crate::store::workspaces::{
    read_workspace, scoped_claim_filter, shard_ids, workspace_replacement_fields,
};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::workspace_claim::{
    workspace_claim, workspace_probe, Action, ClaimCustody, Probe, ProbeCustody, WorkspaceClaim,
    WorkspaceProbe,
};
use mongodb::{bson::DateTime, options::ReturnDocument};

/// How a scoped claim transaction ended before its commit.
enum ScopedClaim {
    Claimed(Box<Workspace>),
    Declined,
    /// No Sandbox matched the child's parent, owner and shard. Carries the
    /// child's `op_lease` read in the same snapshot, or `None` when absent.
    ParentMissing(Option<Document>),
}

impl MongoSandboxStore {
    pub(super) async fn discover_scoped_workspaces(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, DueKey>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|key| !scope.accepts_cursor(key))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.protocol != PROTOCOL_VERSION {
            return Err(SandboxStoreError::Conflict);
        }
        if scope.buckets.is_empty() {
            return Ok(DuePage {
                candidates: Vec::new(),
                next: None,
            });
        }
        let mut filter = work_schema::query(doc! {
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "shard_id": { "$in": shard_ids(scope) },
            "work_pending": true,
            "work_ready_at": { "$lte": now },
            "$and": [
                {"$or": [
                    { "work_lease_expires_at": Bson::Null },
                    { "work_lease_expires_at": { "$lte": now } },
                ]},
                {"$or": [
                    {"status": "preparing", "op_lease.op_kind": "create_workspace"},
                    {"status": "removing", "op_lease.op_kind": "remove_workspace"},
                    {
                        "op_lease": {"$exists": false},
                        "status": "preparing",
                        "record.work.lease": Bson::Null,
                        "record.work.next_fence": 1_i64,
                        "record.work.attempts": 0_i64,
                        "record.work.prepare_recovery": Bson::Null,
                        "record.resolved_commit": Bson::Null,
                    },
                ]},
            ],
        });
        if let Some(key) = after {
            filter = after_workspace(filter, &key.after);
        }
        let mut rows = self
            .workspaces
            .find(filter)
            .sort(doc! { "work_ready_at": 1, "_id": 1 })
            .limit(i64::from(limit))
            .await
            .map_err(unavailable)?;
        let mut candidates = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            let workspace = read_workspace(&row)?;
            let candidate = ScopedCandidate {
                sandbox_id: workspace.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str()),
                id: workspace,
                placement_revision: scope.placement_revision,
            };
            if !scope.accepts(&candidate) {
                return Err(SandboxStoreError::Corrupt(
                    "Workspace discovery returned another shard".into(),
                ));
            }
            candidates.push(candidate);
        }
        let next = candidates
            .last()
            .filter(|_| candidates.len() == usize::from(limit))
            .map(|row| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: (row.id.work.ready_at.clone(), row.id.id.clone()),
            });
        Ok(DuePage { candidates, next })
    }

    pub(super) async fn claim_scoped_workspace(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if scope.protocol != PROTOCOL_VERSION
            || !scope.accepts(candidate)
            || candidate.sandbox_id != candidate.id.sandbox_id
            || !candidate.id.operation_is_due(&now)
        {
            return Ok(None);
        }
        let expected = &candidate.id;
        let mut claimed = expected.clone();
        claimed.work.authority_protocol =
            Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
        claimed
            .claim_work(
                scope.member_instance_id.to_owned(),
                &now,
                lease_expires_at.clone(),
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = expected
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let filter = scoped_claim_filter(scope, candidate, &lease_expires_at)?;
        let update =
            crate::store::work_lease_update::acquisition(workspace_replacement_fields(&claimed)?);
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        match self
            .apply_scoped_workspace_claim(candidate, filter, update, &mut session)
            .await
        {
            Ok(ScopedClaim::Claimed(workspace)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(*workspace)),
                CommitOutcome::Retry(_) => Ok(None),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            Ok(ScopedClaim::ParentMissing(operation)) => {
                let _ = session.abort_guarded().await;
                // Recheck the parent and back off by Mongo time, so a due
                // orphan is not rediscovered on every pass.
                if !WorkAuthority::active() {
                    self.defer_orphaned_workspace_operation(expected, operation.as_ref())
                        .await?;
                }
                Ok(None)
            }
            result => {
                let _ = session.abort_guarded().await;
                result.map(|_| None)
            }
        }
    }

    // formal: blocked — Parent fencing and paired claim writes depend on Mongo
    // snapshot and transaction semantics.
    async fn apply_scoped_workspace_claim(
        &self,
        candidate: &ScopedCandidate<Workspace>,
        filter: Document,
        update: Vec<Document>,
        session: &mut mongodb::ClientSession,
    ) -> Result<ScopedClaim, SandboxStoreError> {
        let workspace = &candidate.id;
        let parent_filter = doc! {
            "_id": candidate.sandbox_id.as_str(),
            "shard_id": i32::from(candidate.shard_id),
            "owner": workspace.owner.as_str(),
            "ledger_maintenance": { "$exists": false },
        };
        let Some(document) = self
            .sandboxes
            .find_one(parent_filter.clone())
            .session(&mut *session)
            .await
            .map_err(unavailable)?
        else {
            // Capture the child's exact custody in the snapshot that missed its parent.
            let revision = signed(workspace.revision, "Workspace revision")
                .map_err(SandboxStoreError::Corrupt)?;
            let child = self
                .workspaces
                .find_one(doc! {"_id": workspace.id.as_str(), "revision": revision})
                .projection(doc! {"op_lease": 1})
                .session(&mut *session)
                .await
                .map_err(unavailable)?;
            let Some(child) = child else {
                return Ok(ScopedClaim::Declined);
            };
            let Some(kind) = workspace.operation_kind() else {
                return Ok(ScopedClaim::Declined);
            };
            let operation = workspace_operation_lease(child.get("op_lease"), kind)?;
            return Ok(ScopedClaim::ParentMissing(operation.cloned()));
        };
        let parent = read_sandbox(&document)?;
        if parent.owner != workspace.owner
            || Self::create_owns_workspace(&document, workspace)
            || parent.retirement_archive_pending()
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.defers_lifecycle_workspace(workspace)
                && !workspace.profile_bootstrap_is_ready(&parent))
            || matches!(
                parent.status,
                layer2_core::sandbox::SandboxStatus::Rotating
                    | layer2_core::sandbox::SandboxStatus::Reviving
            )
        {
            return Ok(ScopedClaim::Declined);
        }
        let revision = signed(parent.revision, "Workspace parent revision")
            .map_err(SandboxStoreError::Corrupt)?;
        let locked = self
            .sandboxes
            .update_one(
                doc! {"$and": [parent_filter, {
                    "revision": revision,
                    "$expr": {"$eq":["$shard_id", i32::from(candidate.shard_id)]},
                }]},
                doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
            )
            .session(&mut *session)
            .await;
        match locked {
            Ok(result) if result.matched_count == 1 => {}
            Ok(_) => return Ok(ScopedClaim::Declined),
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => {
                return Ok(ScopedClaim::Declined)
            }
            Err(error) => return Err(unavailable(error)),
        }
        work_schema::floor::retain(self, session)
            .await
            .map_err(unavailable)?;
        match self
            .workspaces
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await
        {
            Ok(Some(row)) => {
                let mut claimed = read_workspace(&row)?;
                match claim_operation(self, session, &mut claimed).await {
                    Ok(true) => Ok(ScopedClaim::Claimed(Box::new(claimed))),
                    Ok(false) => Ok(ScopedClaim::Declined),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error))
                        if crate::store::sandbox_mongo::is_transient(&error) =>
                    {
                        Ok(ScopedClaim::Declined)
                    }
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error)) => {
                        Err(unavailable(error))
                    }
                }
            }
            Ok(None) => Ok(ScopedClaim::Declined),
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => {
                Ok(ScopedClaim::Declined)
            }
            Err(error) => Err(unavailable(error)),
        }
    }
}

/// Confirm or transfer the numbered lease in the transaction publishing worker custody.
// formal: blocked — The claim adapter selects CreateWorkspace custody. Mongo time,
// retained BSON, the legacy removal path, and the CAS still require store evidence.
async fn claim_operation(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    workspace: &mut Workspace,
) -> Result<bool, ApplyError> {
    let domain = ApplyError::Domain;
    let work = workspace
        .work
        .lease
        .as_ref()
        .ok_or(domain(SandboxStoreError::Conflict))?;
    let holder = &work.holder;
    let id = workspace.id.as_str();
    let work_fence = signed(work.fence, "Workspace work fence")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
    let row = store
        .workspaces
        .find_one(doc! {"_id": id})
        .projection(doc! {
            "op_lease": 1,
            "workspace_operation_claim": 1,
            "workspace_effect_target": 1,
            "claim_time_ms": {"$toLong": "$$NOW"},
            "incumbent_matches_claim": {"$and": [
                operation_binding_matches(),
                {"$eq": ["$workspace_operation_claim.work_fence", work_fence - 1]},
            ]},
        })
        .session(&mut *tx)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(domain(SandboxStoreError::Conflict))?;
    let now = row
        .get_i64("claim_time_ms")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let Some(lease) = (if workspace.status == WorkspaceStatus::Preparing {
        claim_workspace_creation(workspace, &row, work.fence, holder, now)?
    } else {
        claim_workspace_removal(workspace, &row, holder, now)?
    }) else {
        return Ok(false);
    };
    let mut claim = mongodb::bson::serialize_to_document(&lease)
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let operation = claim.clone();
    claim.remove("lease_until_ms");
    claim.insert("work_fence", work_fence);
    claim.insert(
        "originating_fence",
        signed(lease.originating_fence(), "Workspace originating fence")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?,
    );
    let operation_expiry =
        layer2_core::rfc3339_at(DateTime::from_millis(lease.lease_until_ms).to_system_time());
    let expires_at = work.expires_at.clone().min(operation_expiry);
    let update = doc! {"$set": {
        "workspace_operation_claim": claim,
        "work_lease_expires_at": &expires_at,
        "record.work.lease.expires_at": &expires_at,
    }};
    let applied = matches!(
        preempt_with_fence(&store.workspaces, tx, id, operation, update)
            .await
            .map_err(guard_error)?,
        PreemptionOutcome::Applied { fence } if fence == lease.op_fence
    );
    if applied {
        workspace
            .work
            .lease
            .as_mut()
            .ok_or(domain(SandboxStoreError::Conflict))?
            .expires_at = expires_at;
        workspace.hydrate_operation_lease(Some(lease));
    }
    Ok(applied)
}

// formal: blocked — Convert retained BSON presence and decode only when
// the claim adapter permits it. Apply the selected legacy lease constructor.
fn claim_workspace_creation(
    workspace: &Workspace,
    row: &Document,
    work_fence: u64,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let operation = row.get("op_lease");
    let binding_matches = row
        .contains_key("workspace_operation_claim")
        .then(|| row.get_bool("incumbent_matches_claim").unwrap_or(false));
    let probe = workspace_probe(WorkspaceProbe {
        operation_present: operation.is_some(),
        preparing: workspace.status == WorkspaceStatus::Preparing,
        resolved_commit_present: workspace.resolved_commit.is_some(),
        prepare_recovery_present: workspace.work.prepare_recovery.is_some(),
        attempts: workspace.work.attempts,
        custody: ProbeCustody::Mongo {
            staged_work_fence: work_fence,
            binding_matches,
        },
    });
    let kind = MajorOpKind::CreateWorkspace;
    let lease = match (probe, operation) {
        (Probe::Start, _) => ActiveOpLease::successor(
            None,
            format!("workspace:{}:create", workspace.id),
            kind,
            holder.into(),
            now,
        ),
        (Probe::Decode, Some(value)) => {
            let incumbent = decode_incumbent(value)?;
            let custody = if binding_matches.is_some() {
                ClaimCustody::MongoBound
            } else {
                let budget_ms = i64::try_from(kind.hard_deadline().as_millis())
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
                ClaimCustody::MongoUnbound {
                    executing: incumbent.phase == OpExecPhase::Executing,
                    admitted_fence_present: value
                        .as_document()
                        .is_none_or(|lease| lease.contains_key("admitted_fence")),
                    deadline_at_ms: incumbent.deadline_at_ms,
                    budget_ms,
                }
            };
            match workspace_claim(WorkspaceClaim {
                is_create_workspace: incumbent.op_kind == kind,
                incumbent_holder: &incumbent.owner_member,
                requesting_holder: holder,
                lease_until_ms: incumbent.lease_until_ms,
                now_ms: now,
                custody,
            }) {
                Action::Reacquire => incumbent.reacquire_expired(now),
                Action::Transfer => incumbent.take_over(holder.into(), now),
                Action::Resume => Some(incumbent),
                Action::Decline => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    lease
        .map(Some)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
}

// formal: blocked — Preserve the existing RemoveWorkspace-only custody,
// restart and binding rules until the removal migration.
fn claim_workspace_removal(
    workspace: &Workspace,
    row: &Document,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let has_binding = row.contains_key("workspace_operation_claim");
    let Some(value) = row.get("op_lease") else {
        return Ok(None);
    };
    if has_binding && !row.get_bool("incumbent_matches_claim").unwrap_or(false) {
        return Ok(None);
    }
    let incumbent = decode_incumbent(value)?;
    let kind = MajorOpKind::RemoveWorkspace;
    if workspace.status != WorkspaceStatus::Removing
        || incumbent.op_kind != kind
        || incumbent.lease_until_ms > now
    {
        return Ok(None);
    }
    // Only admission publishes a canonical operation before its binding exists.
    let admission_budget_ms = i64::try_from(kind.hard_deadline().as_millis()).ok();
    if !has_binding
        && (incumbent.owner_member != "workspace-admission"
            || incumbent.phase != OpExecPhase::Executing
            || incumbent
                .deadline_at_ms
                .checked_sub(incumbent.lease_until_ms)
                != admission_budget_ms
            || value
                .as_document()
                .is_none_or(|lease| lease.contains_key("admitted_fence")))
    {
        return Ok(None);
    }
    let successor = if row.contains_key("workspace_effect_target") {
        None
    } else {
        workspace.restart_undispatched_removal(&incumbent, holder, now)
    };
    let lease = if successor.is_some() {
        successor
    } else if incumbent.owner_member == holder {
        incumbent.reacquire_expired(now)
    } else {
        incumbent.take_over(holder.into(), now)
    };
    lease
        .map(Some)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
}

// formal: blocked — Retained BSON validation delegates to the existing
// deserializer and preserves its domain error at the transaction boundary.
fn decode_incumbent(value: &Bson) -> Result<ActiveOpLease, ApplyError> {
    mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}
