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
use cma_operation_runner::claim::{
    decode_removal_incumbent, workspace_probe, Probe, ProbeCustody, WorkspaceProbe,
};
use cma_operation_runner::discovery::{append_discovery_row, discovery_cursor};
use cma_operation_runner::transaction::{
    finish_claim, floor_retained, orphan_after_abort, parent_locked, parent_permit, scope_permit,
    stage_numbered, stage_work, ClaimPlacement, ScopePermit, StagedClaim,
};
use cma_operation_runner::writer::{
    applied, binding, next_revision, page, paired_write, plan_creation, plan_removal, ClaimRequest,
    Commit, CreationSnapshot, LeasePlan, ObservedCustody, Page, ParentSnapshot, RemovalSnapshot,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use mongodb::{bson::DateTime, options::ReturnDocument};

/// How a scoped claim transaction ended before its commit.
enum ScopedClaim {
    Claimed(StagedClaim<Box<Workspace>>),
    Declined,
    /// No Sandbox matched the child's parent, owner and shard. Carries the
    /// child's `op_lease` read in the same snapshot, or `None` when absent.
    ParentMissing(Option<Document>),
}

impl MongoSandboxStore {
    // formal: blocked — The Mongo cursor and BSON decoder provide the rows for the scoped page. | scoped_workspace_discovery_skips_a_full_page_of_unrecoverable_legacy_work
    pub(super) async fn discover_scoped_workspaces(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, DueKey>, SandboxStoreError> {
        match page(
            limit,
            MAX_PAGE_SIZE,
            after.is_none_or(|key| scope.accepts_cursor(key)),
            scope.protocol == PROTOCOL_VERSION,
            scope.buckets.is_empty(),
        ) {
            Page::Invalid => return Err(SandboxStoreError::InvalidPage),
            Page::Conflict => return Err(SandboxStoreError::Conflict),
            Page::Empty => {
                return Ok(DuePage {
                    candidates: Vec::new(),
                    next: None,
                });
            }
            Page::Read => {}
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
            let canonical = layer2_core::sandbox_shard_id(workspace.sandbox_id.as_str());
            let candidate = ScopedCandidate {
                sandbox_id: workspace.sandbox_id.clone(),
                shard_id: canonical,
                id: workspace,
                placement_revision: scope.placement_revision,
            };
            let revision = candidate.placement_revision;
            let shard = candidate.shard_id;
            append_discovery_row(
                &mut candidates,
                candidate,
                scope,
                revision,
                shard,
                canonical,
            )
            .map_err(|_| {
                SandboxStoreError::Corrupt("Workspace discovery returned another shard".into())
            })?;
        }
        let next = discovery_cursor(&candidates, limit, scope.placement_revision).map(|cursor| {
            ScopedCursor {
                placement_revision: cursor.placement_revision,
                after: (
                    cursor.after.id.work.ready_at.clone(),
                    cursor.after.id.id.clone(),
                ),
            }
        });
        Ok(DuePage { candidates, next })
    }

    // formal: blocked — The Mongo driver starts, commits or aborts the transaction and reads its terminal outcome. | create_workspace_mongo_claim_aborts_between_leases_and_handles_unknown_commit
    pub(super) async fn claim_scoped_workspace(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let expected = &candidate.id;
        let Some(permit) = scope_permit(
            scope,
            PROTOCOL_VERSION,
            ClaimPlacement {
                revision: candidate.placement_revision,
                shard: candidate.shard_id,
                canonical_shard: layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
                candidate_parent: candidate.sandbox_id.as_str(),
                workspace_parent: expected.sandbox_id.as_str(),
            },
            expected.work_schedule(),
            &now,
        ) else {
            return Ok(None);
        };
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
        claimed.revision = next_revision(expected.revision).ok_or(SandboxStoreError::Conflict)?;
        let filter = scoped_claim_filter(scope, candidate, &lease_expires_at)?;
        let update =
            crate::store::work_lease_update::acquisition(workspace_replacement_fields(&claimed)?);
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        match self
            .apply_scoped_workspace_claim(permit, candidate, filter, update, &mut session)
            .await
        {
            Ok(ScopedClaim::Claimed(staged)) => {
                let commit = match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Commit::Committed,
                    CommitOutcome::Retry(_) => Commit::Retry,
                    CommitOutcome::Unknown(error) => Commit::Unknown(error),
                    CommitOutcome::Failed(error) => Commit::Failed(error),
                };
                finish_claim(staged, commit)
                    .map(|workspace| workspace.map(|workspace| *workspace))
                    .map_err(unavailable)
            }
            Ok(ScopedClaim::ParentMissing(operation)) => {
                // Retry orphan work by Mongo time only outside active work authority.
                let aborted = session.abort_guarded().await;
                if let Some(operation) =
                    orphan_after_abort(operation, aborted, WorkAuthority::active())
                {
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

    // formal: blocked — Mongo ClientSession runs the parent lock, writer-floor retain and staged claims in one transaction. | create_workspace_mongo_claim_aborts_between_leases_and_handles_unknown_commit
    async fn apply_scoped_workspace_claim(
        &self,
        scope_permit: ScopePermit,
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
        let Some(parent_permit) = parent_permit(
            scope_permit,
            ParentSnapshot {
                owner_matches: parent.owner == workspace.owner,
                create_owns_workspace: Self::create_owns_workspace(&document, workspace),
                archive_pending: parent.retirement_archive_pending(),
                capturing: parent.lifecycle.checkpoint_capture.is_some(),
                deferred: parent.defers_lifecycle_workspace(workspace),
                bootstrap_ready: workspace.profile_bootstrap_is_ready(&parent),
                status: parent.status,
            },
            parent.revision,
        ) else {
            return Ok(ScopedClaim::Declined);
        };
        let revision = signed(parent_permit.revision(), "Workspace parent revision")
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
        let locked = match locked {
            Ok(result) => result,
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => {
                return Ok(ScopedClaim::Declined)
            }
            Err(error) => return Err(unavailable(error)),
        };
        let Some(parent) = parent_locked(parent_permit, locked.matched_count) else {
            return Ok(ScopedClaim::Declined);
        };
        let floor = floor_retained(parent, work_schema::floor::retain(self, session).await)
            .map_err(unavailable)?;
        let row = match self
            .workspaces
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await
        {
            Ok(row) => row,
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => {
                return Ok(ScopedClaim::Declined)
            }
            Err(error) => return Err(unavailable(error)),
        };
        let Some(mut work) = stage_work(
            floor,
            row.as_ref().map(read_workspace).transpose()?.map(Box::new),
        ) else {
            return Ok(ScopedClaim::Declined);
        };
        match claim_operation(self, session, &mut work.workspace).await {
            Ok(applied) => {
                Ok(stage_numbered(work, applied)
                    .map_or(ScopedClaim::Declined, ScopedClaim::Claimed))
            }
            Err(ApplyError::Domain(error)) => Err(error),
            Err(ApplyError::Driver(error) | ApplyError::Retry(error))
                if crate::store::sandbox_mongo::is_transient(&error) =>
            {
                Ok(ScopedClaim::Declined)
            }
            Err(ApplyError::Driver(error) | ApplyError::Retry(error)) => Err(unavailable(error)),
        }
    }
}

/// Confirm or transfer the numbered lease in the transaction publishing worker custody.
// formal: blocked — Mongo ClientSession, BSON and the guarded CAS execute the selected custody and expiry. | create_workspace_mongo_claim_orders_through_production_store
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
    let operation_expiry =
        layer2_core::rfc3339_at(DateTime::from_millis(lease.lease_until_ms).to_system_time());
    let plan = paired_write(
        &lease,
        work.fence,
        work.expires_at.clone(),
        operation_expiry,
    );
    let mut claim = mongodb::bson::serialize_to_document(plan.numbered)
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let operation = claim.clone();
    claim.remove("lease_until_ms");
    claim.insert(
        "work_fence",
        signed(plan.binding.work_fence, "Workspace work fence")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?,
    );
    claim.insert(
        "originating_fence",
        signed(plan.binding.origin, "Workspace originating fence")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?,
    );
    let expires_at = plan.ordinary_expiry;
    let update = doc! {"$set": {
        "workspace_operation_claim": claim,
        "work_lease_expires_at": &expires_at,
        "record.work.lease.expires_at": &expires_at,
    }};
    let returned = match preempt_with_fence(&store.workspaces, tx, id, operation, update)
        .await
        .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { fence } => Some(fence),
        PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => None,
    };
    let applied = applied(plan.binding.write_fence, returned);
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

// formal: blocked — BSON preserves raw key presence and exposes decoding errors after the runner permits inspection. | create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact
fn claim_workspace_creation(
    workspace: &Workspace,
    row: &Document,
    work_fence: u64,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let operation = row.get("op_lease");
    let binding_matches = binding(
        row.contains_key("workspace_operation_claim"),
        row.get_bool("incumbent_matches_claim").ok(),
    );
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
    let request = ClaimRequest {
        holder: holder.to_owned(),
        now_ms: now,
    };
    let plan = match (probe, operation) {
        (Probe::Start, None) => plan_creation(
            CreationSnapshot::First {
                operation_id: format!("workspace:{}:create", workspace.id),
            },
            request,
        ),
        (Probe::Decode, Some(value)) => {
            let incumbent = decode_incumbent(value)?;
            let custody = mongo_custody(binding_matches, value);
            let plan = plan_creation(
                CreationSnapshot::Existing {
                    lease: &incumbent,
                    custody,
                },
                request,
            );
            if matches!(plan, LeasePlan::Resume) {
                return Ok(Some(incumbent));
            }
            plan
        }
        _ => return Ok(None),
    };
    match plan {
        LeasePlan::Replace(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Resume | LeasePlan::Restart(_) => {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }
    }
}

// formal: blocked — BSON supplies the raw binding and target and decodes the incumbent for the removal planner. | c2_workspace_mid_remove_recreate_survives_tombstone
fn claim_workspace_removal(
    workspace: &Workspace,
    row: &Document,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let binding_matches = binding(
        row.contains_key("workspace_operation_claim"),
        row.get_bool("incumbent_matches_claim").ok(),
    );
    let Some((lease, custody)) =
        decode_removal_incumbent(row.get("op_lease"), binding_matches, |raw| {
            decode_incumbent(raw).map(|lease| (lease, mongo_custody(binding_matches, raw)))
        })?
    else {
        return Ok(None);
    };
    let plan = plan_removal(
        RemovalSnapshot {
            workspace_status: workspace.status,
            lease: &lease,
            custody,
            target_present: row.contains_key("workspace_effect_target"),
            valid_removal: workspace.has_valid_removal_lease(&lease),
            successor_id: workspace.removal_successor_id(&lease),
        },
        ClaimRequest {
            holder: holder.to_owned(),
            now_ms: now,
        },
    );
    match plan {
        LeasePlan::Replace(lease) | LeasePlan::Restart(lease) => Ok(Some(lease)),
        LeasePlan::Decline => Ok(None),
        LeasePlan::Conflict | LeasePlan::Resume => {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }
    }
}

// formal: blocked — The BSON codec distinguishes a missing origin from a stored null. | create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact
fn mongo_custody(binding_matches: Option<bool>, raw: &Bson) -> ObservedCustody {
    ObservedCustody::Mongo {
        binding_matches,
        origin_key_present: raw
            .as_document()
            .is_none_or(|lease| lease.contains_key("admitted_fence")),
    }
}

// formal: blocked — mongodb::bson::deserialize_from_bson preserves the codec's corruption error. | create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact
fn decode_incumbent(value: &Bson) -> Result<ActiveOpLease, ApplyError> {
    mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    #[test]
    fn mongo_removal_writer_restarts_only_canonical_unpinned_custody_at_deadline() {
        let mut workspace = crate::auth::test_resources::workspace(
            "wks_removal_writer",
            "sbx_removal_writer",
            "owner",
        );
        workspace.status = WorkspaceStatus::Removing;
        workspace.revision = 8;

        for (id, now, pinned, restart) in [
            (
                "workspace:wks_removal_writer:remove:8",
                179_999,
                false,
                false,
            ),
            (
                "workspace:wks_removal_writer:remove:8",
                180_000,
                false,
                true,
            ),
            (
                "workspace:wks_removal_writer:remove:8",
                180_000,
                true,
                false,
            ),
            (
                "workspace:wks_removal_writer:remove:08",
                180_000,
                false,
                false,
            ),
            ("workspace:wks_foreign:remove:8", 180_000, false, false),
        ] {
            let incumbent = ActiveOpLease::successor(
                None,
                id.into(),
                MajorOpKind::RemoveWorkspace,
                "incumbent".into(),
                0,
            )
            .unwrap();
            let mut row = doc! {
                "op_lease": mongodb::bson::serialize_to_bson(&incumbent).unwrap(),
                "workspace_operation_claim": {},
                "incumbent_matches_claim": true,
            };
            if pinned {
                row.insert("workspace_effect_target", Bson::Null);
            }
            let Ok(Some(next)) = claim_workspace_removal(&workspace, &row, "replacement", now)
            else {
                panic!("expired removal must be claimed at {now} for {id}");
            };

            assert_eq!(next.op_fence, 2, "{id}, {now}, {pinned}");
            assert_eq!(next.owner_member, "replacement");
            if restart {
                assert_eq!(next.op_id, "workspace:wks_removal_writer:remove-after:1");
                assert_eq!(next.deadline_at_ms, 360_000);
                assert_eq!(next.originating_fence(), 2);
            } else {
                assert_eq!(next.op_id, id);
                assert_eq!(next.deadline_at_ms, incumbent.deadline_at_ms);
                assert_eq!(next.originating_fence(), 1);
            }
        }
    }
}
