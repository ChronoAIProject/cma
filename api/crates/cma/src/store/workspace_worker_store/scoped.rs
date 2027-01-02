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
use cma_core_store::workspace_worker_store::{
    compare_and_set_lease, due_lease_filter, find_due_leases, lease_fences,
    numbered_lease_documents, read_numbered_lease, read_orphan_lease, scoped_evidence,
};
use cma_operation_runner::claim::decode_removal_incumbent;
use cma_operation_runner::discovery::{append_discovery_row, discovery_cursor};
use cma_operation_runner::fenced_timeout::create_workspace_claim_creation::{
    workspace_mongo_creation, workspace_mongo_creation_read, WorkspaceCreationFailure,
    WorkspaceCreationProbe, WorkspaceCreationRead, WorkspaceMongoCreation,
};
use cma_operation_runner::fenced_timeout::create_workspace_claim_entry::{
    workspace_numbered_clock, workspace_numbered_row, workspace_ordinary_proposal,
    WorkspaceNumberedReadError, WorkspaceNumberedRoute, WorkspaceOrdinaryProposalError,
};
use cma_operation_runner::fenced_timeout::create_workspace_claim_transaction::{
    workspace_claim_finish, workspace_claim_hydration, workspace_numbered_claim,
    WorkspaceClaimFailure, WorkspaceClaimFinish, WorkspaceClaimHydration, WorkspaceClaimStage,
    WorkspaceNumberedFault,
};
use cma_operation_runner::fenced_timeout::create_workspace_parent_read::{
    workspace_claim_parent_read, workspace_orphan_child_read, workspace_orphan_lease,
    WorkspaceClaimParentRead, WorkspaceOrphanChildRead,
};
use cma_operation_runner::transaction::{
    finish_claim, floor_retained, orphan_after_abort, parent_locked, parent_permit, scope_permit,
    stage_work, ClaimPlacement, ScopePermit, StagedClaim,
};
use cma_operation_runner::writer::{
    binding, paired_write, ClaimRequest, Commit, ObservedCustody, Page, ParentSnapshot,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{SandboxModelError, WorkspaceWorkLease};
use mongodb::bson::DateTime;

// The orphan carries the child's exact op_lease from the parent-missing snapshot.
type ScopedClaim = WorkspaceClaimStage<StagedClaim<Box<Workspace>>, Option<Document>>;

impl MongoSandboxStore {
    // formal: blocked — The Mongo cursor and BSON decoder provide the rows for the scoped page. | scoped_workspace_discovery_skips_a_full_page_of_unrecoverable_legacy_work
    pub(super) async fn discover_scoped_workspaces(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, DueKey>, SandboxStoreError> {
        match scoped_evidence::scoped_page(scope, after, limit) {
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
        let mut filter = work_schema::query(due_lease_filter(
            DOCUMENT_SCHEMA_VERSION,
            shard_ids(scope),
            now,
        ));
        if let Some(key) = after {
            filter = after_workspace(filter, &key.after);
        }
        let mut rows = find_due_leases(&self.workspaces, filter, limit)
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

    // Orphan custody also runs through orphan_deferral_preserves_custody_changed_after_the_snapshot.
    // formal: blocked — Execute the selected scoped claim through the Mongo transaction and orphan retry. | Mongo ClientSession, Workspace BSON and active work authority | A staged numbered claim returns only after confirmed commit. A missing parent can defer only its exact orphan after abort. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::claim_contract_tests::create_workspace_mongo_claim_aborts_between_leases_and_handles_unknown_commit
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
        let proposal = workspace_ordinary_proposal(
            expected.work_schedule(),
            expected.revision,
            expected.work.next_fence,
            scope.member_instance_id.to_owned(),
            &now,
            lease_expires_at.clone(),
        )
        .map_err(|error| match error {
            WorkspaceOrdinaryProposalError::InvalidLease => SandboxStoreError::Corrupt(
                SandboxModelError::invalid_value("workspace.work.lease").to_string(),
            ),
            WorkspaceOrdinaryProposalError::FenceExhausted => SandboxStoreError::Corrupt(
                SandboxModelError::invalid_value("workspace.work.next_fence").to_string(),
            ),
            WorkspaceOrdinaryProposalError::RevisionExhausted => SandboxStoreError::Conflict,
        })?;
        let mut claimed = expected.clone();
        claimed.work.authority_protocol =
            Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
        claimed.work.next_fence = proposal.next_fence;
        claimed.work.lease = Some(WorkspaceWorkLease {
            holder: proposal.holder,
            fence: proposal.fence,
            expires_at: proposal.expiry,
        });
        claimed.revision = proposal.revision;
        let filter = scoped_claim_filter(scope, candidate, &lease_expires_at)?;
        let update =
            crate::store::work_lease_update::acquisition(workspace_replacement_fields(&claimed)?);
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let staged = self
            .apply_scoped_workspace_claim(permit, candidate, filter, update, &mut session)
            .await;
        match workspace_claim_finish(staged) {
            WorkspaceClaimFinish::Commit(staged) => {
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
            WorkspaceClaimFinish::AbortOrphan(operation) => {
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
            WorkspaceClaimFinish::Abort(result) => {
                let _ = session.abort_guarded().await;
                result.map(|()| None)
            }
        }
    }

    // A missing parent also runs through scoped_orphan_claim_distinguishes_absent_and_malformed_custody.
    // formal: blocked — Run the Runner-selected staged reads and writes through one Mongo snapshot. | Mongo ClientSession, BSON and writer floor | A missing parent reads the matching child before an orphan can be deferred. An admitted parent must lock and retain the writer floor before either paired claim stage. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::claim_contract_tests::create_workspace_mongo_claim_aborts_between_leases_and_handles_unknown_commit
    async fn apply_scoped_workspace_claim(
        &self,
        scope_permit: ScopePermit,
        candidate: &ScopedCandidate<Workspace>,
        filter: Document,
        update: Vec<Document>,
        session: &mut mongodb::ClientSession,
    ) -> Result<ScopedClaim, SandboxStoreError> {
        let workspace = &candidate.id;
        let read = scoped_evidence::rules::parent_read(
            candidate.sandbox_id.as_str(),
            candidate.shard_id,
            workspace.owner.as_str(),
        );
        let parent_row = self
            .sandboxes
            .find_one(scoped_evidence::encode_parent_read(&read))
            .session(&mut *session)
            .await;
        let document = match workspace_claim_parent_read(parent_row, workspace.revision) {
            WorkspaceClaimParentRead::Found(document) => document,
            WorkspaceClaimParentRead::Unavailable(error) => return Err(unavailable(error)),
            WorkspaceClaimParentRead::RevisionCorrupt => {
                return Err(SandboxStoreError::Corrupt(
                    "Workspace revision exceeds the BSON integer range".into(),
                ));
            }
            WorkspaceClaimParentRead::ReadChild(revision) => {
                let child = read_orphan_lease(&self.workspaces, session, workspace.id.as_str(), revision)
                    .await;
                let (child, kind) = match workspace_orphan_child_read(child, workspace.operation_kind()) {
                    WorkspaceOrphanChildRead::Unavailable(error) => return Err(unavailable(error)),
                    WorkspaceOrphanChildRead::Declined => return Ok(ScopedClaim::Declined),
                    WorkspaceOrphanChildRead::Decode { child, kind } => (child, kind),
                };
                return workspace_orphan_lease(
                    workspace_operation_lease(child.get("op_lease"), kind)
                        .map(|operation| operation.cloned()),
                );
            }
        };
        let parent = read_sandbox(&document)?;
        let Some(parent_permit) = parent_permit(
            scope_permit,
            ParentSnapshot {
                parent_owner: parent.owner.as_str(),
                workspace_owner: workspace.owner.as_str(),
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
        let (parent_filter, update_parent) = scoped_evidence::parent_lock_documents(
            scoped_evidence::rules::parent_lock(read, revision),
        );
        let locked = self
            .sandboxes
            .update_one(parent_filter, update_parent)
            .session(&mut *session)
            .await;
        let locked = match locked {
            Ok(result) => result,
            Err(error) => {
                scoped_evidence::rules::claim_error(
                    crate::store::sandbox_mongo::is_transient(&error),
                    error,
                )
                .map_err(unavailable)?;
                return Ok(ScopedClaim::Declined);
            }
        };
        let Some(parent) = parent_locked(parent_permit, locked.matched_count) else {
            return Ok(ScopedClaim::Declined);
        };
        let floor = floor_retained(parent, work_schema::floor::retain(self, session).await)
            .map_err(unavailable)?;
        let row = match compare_and_set_lease(&self.workspaces, session, filter, update).await {
            Ok(row) => row,
            Err(error) => {
                scoped_evidence::rules::claim_error(
                    crate::store::sandbox_mongo::is_transient(&error),
                    error,
                )
                .map_err(unavailable)?;
                return Ok(ScopedClaim::Declined);
            }
        };
        let Some(mut work) = stage_work(
            floor,
            row.as_ref().map(read_workspace).transpose()?.map(Box::new),
        ) else {
            return Ok(ScopedClaim::Declined);
        };
        let numbered = claim_operation(self, session, &mut work.workspace)
            .await
            .map_err(|error| match error {
                ApplyError::Domain(error) => WorkspaceNumberedFault::Domain(error),
                ApplyError::Driver(error) | ApplyError::Retry(error) => {
                    WorkspaceNumberedFault::Driver {
                        transient: crate::store::sandbox_mongo::is_transient(&error),
                        error,
                    }
                }
            });
        workspace_numbered_claim(work, numbered).map_err(|error| match error {
            WorkspaceClaimFailure::Domain(error) => error,
            WorkspaceClaimFailure::Driver(error) => unavailable(error),
        })
    }
}

/// Confirm or transfer the numbered lease in the transaction publishing worker custody.
// formal: blocked — Apply the selected ordinary and numbered custody through one guarded Workspace write. | Mongo ClientSession, BSON and server clock | Only the exact returned numbered fence hydrates both leases, with the ordinary expiry bounded by the admitted numbered lease. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::claim_contract_tests::create_workspace_mongo_claim_orders_through_production_store
async fn claim_operation(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    workspace: &mut Workspace,
) -> Result<bool, ApplyError> {
    let domain = ApplyError::Domain;
    let work = scoped_evidence::rules::claim_input(workspace.work.lease.as_ref())
        .map_err(|()| domain(SandboxStoreError::Conflict))?;
    let holder = &work.holder;
    let id = workspace.id.as_str();
    let fences = lease_fences(work.fence).ok_or_else(|| {
        domain(SandboxStoreError::Corrupt(
            "Workspace work fence exceeds the BSON integer range".into(),
        ))
    })?;
    let observed = read_numbered_lease(
        &store.workspaces,
        tx,
        id,
        operation_binding_matches(),
        fences,
    )
    .await;
    let row = workspace_numbered_row(observed).map_err(|error| match error {
        WorkspaceNumberedReadError::Missing => domain(SandboxStoreError::Conflict),
        WorkspaceNumberedReadError::Driver(error) => ApplyError::Driver(error),
    })?;
    let route = workspace_numbered_clock(workspace.status, row.get_i64("claim_time_ms"))
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let lease = match route {
        WorkspaceNumberedRoute::Creation(now) => {
            claim_workspace_creation(workspace, &row, work.fence, holder, now)?
        }
        WorkspaceNumberedRoute::Removal(now) => claim_workspace_removal(workspace, &row, holder, now)?,
    };
    let Some(lease) = lease else {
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
    let lease_document = mongodb::bson::serialize_to_document(plan.numbered)
        .map_err(|error| domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let work_fence = signed(plan.binding.work_fence, "Workspace work fence")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
    let originating_fence = signed(plan.binding.origin, "Workspace originating fence")
        .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
    let expires_at = plan.ordinary_expiry;
    let (operation, update) =
        numbered_lease_documents(lease_document, work_fence, originating_fence, &expires_at);
    let returned = match preempt_with_fence(&store.workspaces, tx, id, operation, update)
        .await
        .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { fence } => Some(fence),
        PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => None,
    };
    let Some(WorkspaceClaimHydration { ordinary, expiry, numbered }) = workspace_claim_hydration(
        returned,
        workspace.work.lease.as_mut(),
        lease,
        expires_at,
    )
    .map_err(|_| domain(SandboxStoreError::Conflict))?
    else {
        return Ok(false);
    };
    ordinary.expires_at = expiry;
    workspace.hydrate_operation_lease(Some(numbered));
    Ok(true)
}

// formal: blocked — Project the raw Mongo binding before decoding any numbered lease. | BSON and Serde | The Runner declines mismatched custody before decoder execution, retains exact errors and selects the first or existing numbered lease. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::claim_contract_tests::create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact
fn claim_workspace_creation(
    workspace: &Workspace,
    row: &Document,
    work_fence: u64,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let action = workspace_mongo_creation_read(
        WorkspaceCreationProbe {
            workspace: workspace.id.as_str(),
            status: workspace.status,
            resolved_commit_present: workspace.resolved_commit.is_some(),
            recovery_present: workspace.work.prepare_recovery.is_some(),
            attempts: workspace.work.attempts,
            staged_work_fence: work_fence,
            binding_present: row.contains_key("workspace_operation_claim"),
            binding_projection: row.get_bool("incumbent_matches_claim").ok(),
        },
        row.get("op_lease"),
    );
    let observed = match action {
        WorkspaceCreationRead::Start(operation_id) => WorkspaceMongoCreation::First { operation_id },
        WorkspaceCreationRead::Decode { raw, binding_matches } => WorkspaceMongoCreation::Incumbent {
            decoded: decode_incumbent(raw),
            binding_matches,
            origin_key_present: scoped_evidence::admitted_origin_present(raw),
        },
        WorkspaceCreationRead::Decline => return Ok(None),
    };
    workspace_mongo_creation(observed, ClaimRequest { holder: holder.to_owned(), now_ms: now })
        .map_err(|error| match error {
            WorkspaceCreationFailure::Decode(error) => error,
            WorkspaceCreationFailure::Conflict => ApplyError::Domain(SandboxStoreError::Conflict),
        })
}

// formal: no decision — Forward the raw BSON binding and incumbent through cma_operation_runner::fenced_timeout::remove_workspace_store::removal_binding_read and cma_operation_runner::claim::decode_removal_incumbent, then apply cma_core_store::operation_rules::workspace_claim_rules::workspace_removal_claim.
fn claim_workspace_removal(
    workspace: &Workspace,
    row: &Document,
    holder: &str,
    now: i64,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    use cma_core_store::operation_rules::workspace_claim_rules::{
        workspace_removal_claim, WorkspaceRemovalClaim, WorkspaceRemovalClaimError,
    };

    let binding_matches = cma_operation_runner::fenced_timeout::remove_workspace_store::removal_binding_read(
        row.contains_key("workspace_operation_claim"),
        row.get_bool("incumbent_matches_claim"),
    );
    let observed = decode_removal_incumbent(row.get("op_lease"), binding_matches, |raw| {
        decode_incumbent(raw).map(|lease| (lease, mongo_custody(binding_matches, raw)))
    });
    workspace_removal_claim(
        observed,
        WorkspaceRemovalClaim {
            workspace: workspace.id.as_str(),
            status: workspace.status,
            revision: workspace.revision,
            target_present: row.contains_key("workspace_effect_target"),
            request: ClaimRequest {
                holder: holder.to_owned(),
                now_ms: now,
            },
        },
    )
    .map_err(|error| match error {
        WorkspaceRemovalClaimError::Decode(error) => error,
        WorkspaceRemovalClaimError::Conflict => ApplyError::Domain(SandboxStoreError::Conflict),
    })
}

// formal: no decision — Forward the original binding and cma_core_store::workspace_worker_store::scoped_evidence::admitted_origin_present for the exact raw incumbent.
fn mongo_custody(binding_matches: Option<bool>, raw: &Bson) -> ObservedCustody {
    ObservedCustody::Mongo {
        binding_matches,
        origin_key_present:
            cma_core_store::workspace_worker_store::scoped_evidence::admitted_origin_present(raw),
    }
}

// formal: blocked — mongodb::bson::deserialize_from_bson preserves the codec's corruption error. | BSON decoder | Only a selected actual raw numbered lease reaches decoding; an error preserves the original corruption detail. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::claim_contract_tests::create_workspace_mongo_binding_refuses_before_decoding_and_leaves_both_rows_intact
fn decode_incumbent(value: &Bson) -> Result<ActiveOpLease, ApplyError> {
    mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::lifecycle::MajorOpKind;

    #[test]
    fn mongo_removal_claim_distinguishes_missing_and_null_admitted_fence() {
        let mut workspace = crate::auth::test_resources::workspace(
            "wks_removal_origin",
            "sbx_removal_origin",
            "owner",
        );
        workspace.status = WorkspaceStatus::Removing;
        workspace.revision = 8;

        let mut incumbent = ActiveOpLease::successor(
            None,
            "workspace:wks_removal_origin:remove:8".into(),
            MajorOpKind::RemoveWorkspace,
            "workspace-admission".into(),
            0,
        )
        .unwrap();
        incumbent.lease_until_ms = 0;
        let absent = mongodb::bson::serialize_to_document(&incumbent).unwrap();
        assert!(!absent.contains_key("admitted_fence"));
        let mut present = absent.clone();
        present.insert("admitted_fence", Bson::Null);

        let absent = Bson::Document(absent);
        let present = Bson::Document(present);
        assert_eq!(decode_incumbent(&absent).ok().as_ref(), Some(&incumbent));
        assert_eq!(decode_incumbent(&present).ok().as_ref(), Some(&incumbent));
        assert!(matches!(
            mongo_custody(None, &absent),
            ObservedCustody::Mongo {
                binding_matches: None,
                origin_key_present: false,
            }
        ));
        assert!(matches!(
            mongo_custody(None, &present),
            ObservedCustody::Mongo {
                binding_matches: None,
                origin_key_present: true,
            }
        ));

        let absent = doc! { "op_lease": absent };
        let present = doc! { "op_lease": present };

        let mut bound = present.clone();
        bound.insert("workspace_operation_claim", doc! {});
        assert!(matches!(claim_workspace_removal(&workspace, &bound, "worker", 0), Ok(None)));
        for projection in [Bson::Null, Bson::String("true".into()), Bson::Boolean(false)] {
            bound.insert("incumbent_matches_claim", projection);
            assert!(matches!(claim_workspace_removal(&workspace, &bound, "worker", 0), Ok(None)));
        }
        bound.insert("incumbent_matches_claim", true);
        let Ok(Some(bound_claim)) = claim_workspace_removal(&workspace, &bound, "worker", 0) else {
            panic!("an exact bound incumbent can transfer even with an explicit origin field");
        };
        assert_eq!(bound_claim.op_id, incumbent.op_id);
        assert_eq!(bound_claim.op_fence, 2);
        assert_eq!(bound_claim.originating_fence(), 1);
        let Ok(Some(claimed)) = claim_workspace_removal(&workspace, &absent, "worker", 0) else {
            panic!("canonical unbound removal with no origin key must transfer");
        };
        assert_eq!(claimed.op_id, incumbent.op_id);
        assert_eq!(claimed.op_kind, MajorOpKind::RemoveWorkspace);
        assert_eq!(claimed.op_fence, 2);
        assert_eq!(claimed.originating_fence(), 1);
        assert_eq!(claimed.owner_member, "worker");
        assert_eq!(claimed.deadline_at_ms, incumbent.deadline_at_ms);
        assert!(matches!(
            claim_workspace_removal(&workspace, &present, "worker", 0),
            Ok(None)
        ));
    }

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
