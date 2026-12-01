//! Scoped Workspace discovery and acquisition.

use super::*;
use crate::store::sandbox_mongo::{commit_transaction, signed, start_transaction, CommitOutcome};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::workspaces::{
    read_workspace, scoped_claim_filter, shard_ids, workspace_replacement_fields,
};
use mongodb::options::ReturnDocument;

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
                        "record.work.step": "prepare",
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
            || !candidate.id.work.is_due(&now)
        {
            return Ok(None);
        }
        let expected = &candidate.id;
        let mut claimed = expected.clone();
        claimed.work.authority_protocol =
            Some(layer2_core::sandbox::store::WorkAuthorityProtocol::RenewedV1);
        claimed
            .work
            .claim(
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
            Ok(Some(workspace)) => match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(workspace)),
                CommitOutcome::Retry(_) => Ok(None),
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            },
            result => {
                let _ = session.abort_guarded().await;
                result
            }
        }
    }

    async fn apply_scoped_workspace_claim(
        &self,
        candidate: &ScopedCandidate<Workspace>,
        filter: Document,
        update: Vec<Document>,
        session: &mut mongodb::ClientSession,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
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
            return Ok(None);
        };
        let parent = read_sandbox(&document)?;
        if parent.owner != workspace.owner
            || parent.retirement_archive_pending()
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.defers_lifecycle_workspace(workspace)
                && !workspace.profile_bootstrap_is_ready(&parent))
            || parent.status == layer2_core::sandbox::SandboxStatus::Rotating
        {
            return Ok(None);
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
            Ok(_) => return Ok(None),
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => return Ok(None),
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
                use crate::store::workspace_admission::ApplyError;
                match crate::store::work_publication::workspace::claim_operation(
                    self,
                    session,
                    &mut claimed,
                )
                .await
                {
                    Ok(applied) => Ok(applied.then_some(claimed)),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error))
                        if crate::store::sandbox_mongo::is_transient(&error) =>
                    {
                        Ok(None)
                    }
                    Err(ApplyError::Driver(error) | ApplyError::Retry(error)) => {
                        Err(unavailable(error))
                    }
                }
            }
            Ok(None) => Ok(None),
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => Ok(None),
            Err(error) => Err(unavailable(error)),
        }
    }
}
