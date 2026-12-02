use super::super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::super::{resource_access, sandbox_events, sandboxes};
use super::atomic_pause_revive::{conflict, corrupt, guarded_error, numeric_matches};
use super::{records, ApplyError, Change};
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError as RetainedApplyError;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::control::*;
use layer2_core::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession,
};

pub(super) async fn apply(
    store: &MongoSandboxStore,
    change: &Change<'_>,
    session: &mut ClientSession,
) -> Result<SandboxControlRecord, ApplyError> {
    let (record, proof) = match change {
        Change::Reserve(record, proof, new_commitment) => {
            return reserve(store, record, proof, *new_commitment, session).await
        }
        Change::Apply(record, proof) => (*record, Some(*proof)),
        Change::Reject(record, _) => (*record, None),
    };
    require_queued(store, record, session).await?;
    let at = layer2_core::now_rfc3339();
    let next = match change {
        Change::Reject(_, reason) => record.rejected(*reason, &at)?,
        Change::Apply(..) => {
            let proof = proof.expect("apply carries proof");
            if proof.envelope() != &record.envelope {
                return Err(SandboxControlError::Conflict.into());
            }
            let snapshot =
                resource_access::read_execution_snapshot(store, &record.envelope.target(), session)
                    .await?;
            proof
                .validate_snapshot(&snapshot)
                .map_err(|_| SandboxControlError::Conflict)?;
            // Serialize policy mutation and concurrent resource activity even
            // for an already-satisfied command that only writes a receipt.
            resource_access::fence_lineage(store, &snapshot, session).await?;
            let plan = plan_sandbox_control(record, &snapshot.lineage.sandbox, &at, None)?;
            let plan = if let SandboxControlPlan::Transition { sandbox, .. } = &plan {
                if store
                    .legacy_reuse_blocks_quiescence(&snapshot.lineage.sandbox, sandbox, session)
                    .await?
                {
                    SandboxControlPlan::Reject(SandboxControlFailure::NotEligible)
                } else {
                    plan
                }
            } else {
                plan
            };
            let mut next = record.clone();
            next.revision = 2;
            match plan {
                SandboxControlPlan::Reject(reason) => next = record.rejected(reason, &at)?,
                SandboxControlPlan::NoChange { disposition } => {
                    next.status = SandboxControlStatus::Applied {
                        at: at.clone(),
                        sandbox_revision: snapshot.lineage.sandbox.revision,
                        disposition,
                    };
                    next.execution_audit =
                        Some(proof.audit().map_err(|_| SandboxControlError::Conflict)?);
                }
                SandboxControlPlan::Transition { sandbox, event } => {
                    let fields = sandboxes::sandbox_replacement_fields(&sandbox)
                        .map_err(|_| SandboxControlError::Corrupt)?;
                    let result = store.sandboxes.update_one(
                        crate::store::work_schema::query(doc! { "channel_reuse_cleanup_execution": { "$exists": false }, "_id": sandbox.id.as_str(), "revision": snapshot.lineage.sandbox.revision as i64, "document_schema_version": DOCUMENT_SCHEMA_VERSION }),
                        crate::store::work_lease_update::replacement(fields),
                    ).session(&mut *session).await?;
                    if result.matched_count != 1 {
                        return Err(SandboxControlError::Conflict.into());
                    }
                    crate::store::sandbox_usage::save::record_saved(
                        store,
                        session,
                        &sandbox,
                        snapshot.lineage.sandbox.revision,
                    )
                    .await
                    .map_err(|error| match error {
                        sandbox_events::TransactionEventError::Driver(error) => {
                            ApplyError::Driver(error)
                        }
                        sandbox_events::TransactionEventError::Domain(_) => {
                            ApplyError::Domain(SandboxControlError::Corrupt)
                        }
                    })?;
                    sandbox_events::append_in_transaction(
                        store,
                        session,
                        &sandbox.id,
                        at.clone(),
                        event,
                    )
                    .await
                    .map_err(|error| match error {
                        sandbox_events::TransactionEventError::Driver(error) => {
                            ApplyError::Driver(error)
                        }
                        sandbox_events::TransactionEventError::Domain(_) => {
                            ApplyError::Domain(SandboxControlError::Corrupt)
                        }
                    })?;
                    next.status = SandboxControlStatus::Applied {
                        at,
                        sandbox_revision: sandbox.revision,
                        disposition: SandboxControlDisposition::Scheduled,
                    };
                    next.execution_audit =
                        Some(proof.audit().map_err(|_| SandboxControlError::Conflict)?);
                }
            }
            next
        }
        Change::Reserve(..) => unreachable!(),
    };
    next.validate()?;
    let replaced = store
        .sandbox_controls
        .replace_one(
            doc! { "_id": record.envelope.command_id.as_str(), "revision": 1_i64, "queued": true },
            records::document(&next)?,
        )
        .session(session)
        .await?;
    if replaced.matched_count != 1 {
        return Err(SandboxControlError::Conflict.into());
    }
    Ok(next)
}

async fn reserve(
    store: &MongoSandboxStore,
    record: &SandboxControlRecord,
    proof: &SandboxControlAuthorization,
    new_commitment: Result<(), layer2_core::admission::AdmissionRefusal>,
    session: &mut ClientSession,
) -> Result<SandboxControlRecord, ApplyError> {
    record.validate()?;
    if !record.queued() || proof.envelope() != &record.envelope {
        return Err(SandboxControlError::Invalid.into());
    }
    if record.admission_audit != proof.audit().map_err(|_| SandboxControlError::Conflict)? {
        return Err(SandboxControlError::Conflict.into());
    }
    let snapshot =
        resource_access::read_execution_snapshot(store, &record.envelope.target(), session).await?;
    proof
        .validate_snapshot(&snapshot)
        .map_err(|_| SandboxControlError::Conflict)?;
    resource_access::fence_lineage(store, &snapshot, session).await?;
    if let Some(previous) = store
        .sandbox_controls
        .find_one(doc! { "scope": record.envelope.scope(), "key_sha256": &record.key_sha256 })
        .session(&mut *session)
        .await?
    {
        return Ok(record.replay(records::read(&previous)?)?);
    }
    new_commitment.map_err(SandboxControlError::from)?;
    if record.envelope.expected_revision != snapshot.lineage.sandbox.revision
        || record.expired(&layer2_core::now_rfc3339())?
    {
        return Err(SandboxControlError::Conflict.into());
    }
    if let Some(pending) = store
        .sandbox_controls
        .find_one(doc! { "sandbox_id": record.envelope.sandbox_id.as_str(), "queued": true })
        .session(&mut *session)
        .await?
    {
        records::read(&pending)?;
        return Err(SandboxControlError::Busy.into());
    }
    if store
        .sandbox_controls
        .find_one(doc! { "_id": record.envelope.command_id.as_str() })
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Err(SandboxControlError::Conflict.into());
    }
    store
        .sandbox_controls
        .insert_one(records::document(record)?)
        .session(session)
        .await?;
    Ok(record.clone())
}

async fn require_queued(
    store: &MongoSandboxStore,
    expected: &SandboxControlRecord,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    expected.validate()?;
    if !expected.queued() {
        return Err(SandboxControlError::Conflict.into());
    }
    let actual = store
        .sandbox_controls
        .find_one(doc! { "_id": expected.envelope.command_id.as_str() })
        .session(session)
        .await?
        .ok_or(SandboxControlError::Conflict)?;
    if &records::read(&actual)? != expected {
        return Err(SandboxControlError::Conflict.into());
    }
    Ok(())
}

impl MongoSandboxStore {
    pub(super) async fn read_retained_admission(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: AdmissionRequest<'_>,
    ) -> Result<Document, RetainedApplyError> {
        let row = self
            .sandboxes
            .find_one(doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() })
            .session(session)
            .await
            .map_err(RetainedApplyError::Driver)?
            .ok_or(RetainedApplyError::Domain(SandboxStoreError::NotFound))?;
        validate_retained_admission(&row, expected, request)?;
        Ok(row)
    }

    pub(super) async fn retained_successor(
        &self,
        row: &Document,
        kind: MajorOpKind,
        id: &str,
        member: &str,
        admitted_at_ms: Option<i64>,
    ) -> Result<ActiveOpLease, RetainedApplyError> {
        let previous = match row.get("op_lease") {
            None | Some(Bson::Null) => None,
            Some(value) => Some(
                bson::deserialize_from_bson::<ActiveOpLease>(value.clone())
                    .map_err(|error| corrupt(error.to_string()))?,
            ),
        };
        let now = match admitted_at_ms {
            Some(admitted_at_ms) => admitted_at_ms,
            None => self
                .client
                .database("admin")
                .run_command(doc! { "hello": 1 })
                .await
                .map_err(RetainedApplyError::Driver)?
                .get_datetime("localTime")
                .map_err(|error| corrupt(error.to_string()))?
                .timestamp_millis(),
        };
        ActiveOpLease::successor(previous.as_ref(), id.into(), kind, member.into(), now)
            .ok_or_else(conflict)
    }

    pub(super) async fn stage_retained_operation(
        &self,
        session: &mut ClientSession,
        previous: &Sandbox,
        row: &Document,
        next: &Sandbox,
        lease: &ActiveOpLease,
        mut fields: Document,
    ) -> Result<(), RetainedApplyError> {
        let lease_document =
            bson::serialize_to_document(lease).map_err(|error| corrupt(error.to_string()))?;
        fields.insert("op_lease", lease_document);
        let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let predicate = lifecycle_admission_filter(
            previous.id.as_str(),
            previous.operation_lease().map(|lease| lease.op_fence),
            previous.status.as_str(),
            doc! {
                "owner": previous.owner.as_str(),
                "revision": signed(previous.revision, "predecessor revision").map_err(corrupt)?,
                "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
                "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                "channel_reuse_cleanup_execution": { "$exists": false },
                "$expr": { "$and": [
                    { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
                    { "$lte": [lease.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, lease_ms] }] },
                ] },
            },
        )
        .map_err(guarded_error)?;
        let predicate = crate::store::work_publication::sandbox(predicate, previous.id.as_str())
            .map_err(RetainedApplyError::Domain)?;
        let advanced = self
            .sandboxes
            .update_one(
                crate::store::work_schema::query(predicate),
                doc! {
                    "$set": fields,
                    "$unset": {
                        "op_retry_at_ms": "",
                        "op_rollback_cause": "",
                        "op_committed_phase": "",
                        "op_revive_dispatch": "",
                        "op_revive_receipt_sha256": "",
                        "op_revive_rollback_sha256": "",
                        "op_revive_rollback_suspend_permit": "",
                        "op_runtime_transition_permit": "",
                        "op_pause_receipt_sha256": "",
                    },
                },
            )
            .session(&mut *session)
            .await
            .map_err(RetainedApplyError::Driver)?;
        if advanced.matched_count != 1 {
            return Err(conflict());
        }
        crate::store::sandbox_usage::save::record_saved(self, session, next, previous.revision)
            .await?;
        sandbox_events::append_in_transaction(
            self,
            session,
            &next.id,
            next.updated_at.clone(),
            SandboxEventKind::StatusChanged {
                from: previous.status,
                to: next.status,
            },
        )
        .await?;
        tracing::debug!(
            sandbox_id = %next.id,
            operation_id = %lease.op_id,
            operation = ?lease.op_kind,
            fence = lease.op_fence,
            generation = next.lifecycle.runtime_generation_high_water,
            "staged retained Sandbox operation"
        );
        Ok(())
    }
}

pub(super) fn validate_retained_admission(
    row: &Document,
    expected: &Sandbox,
    request: AdmissionRequest<'_>,
) -> Result<(), RetainedApplyError> {
    let current = sandboxes::read_sandbox(row).map_err(RetainedApplyError::Domain)?;
    let status = row
        .get("status")
        .cloned()
        .and_then(|value| bson::deserialize_from_bson::<SandboxStatus>(value).ok());
    if current != *expected
        || status.is_none_or(|status| {
            admit(AdmissionState::new(status), request) != AdmissionDecision::Admit
        })
        || row.contains_key("channel_reuse_cleanup_execution")
        || row
            .get("pending_followup_update")
            .is_some_and(|value| value != &Bson::Null)
    {
        return Err(conflict());
    }
    Ok(())
}

pub(super) fn retained_operation_fields(
    row: &Document,
    next: &Sandbox,
    owner_epoch: u64,
) -> Result<Document, RetainedApplyError> {
    let claim = next
        .lifecycle
        .home
        .as_ref()
        .filter(|home| !home.released && home.receipt.is_some())
        .and_then(|home| home.native_pool.as_ref())
        .filter(|native| !native.cleaned && native.cleanup.is_none())
        .and_then(|native| native.claim.as_ref())
        .ok_or_else(conflict)?;
    let shard_id = i32::from(layer2_core::sandbox_shard_id(next.id.as_str()));
    if row
        .get("shard_id")
        .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, i64::from(shard_id)))
    {
        return Err(corrupt("Sandbox shard disagrees with its identity".into()));
    }
    let epoch = signed(owner_epoch, "owner epoch").map_err(corrupt)?;
    if epoch == 0
        || row
            .get("owner_epoch")
            .filter(|value| {
                **value != Bson::Null
                    || row
                        .get("op_lease")
                        .is_some_and(|lease| lease != &Bson::Null)
            })
            .is_some_and(|value| !numeric_matches(value, epoch))
    {
        return Err(conflict());
    }
    let mut fields =
        sandboxes::sandbox_replacement_fields(next).map_err(RetainedApplyError::Domain)?;
    fields.insert("shard_id", shard_id);
    fields.insert("owner_epoch", epoch);
    fields.insert("op_attempt", 0_i64);
    // The retained claim remains the allocation authority until the worker
    // observes the exact controller belonging to the admitted operation.
    fields.insert(
        "op_quiescence_target",
        doc! {
            "kind": "allocation",
            "allocation_id": next.id.as_str(),
            "claim": { "uid": &claim.uid, "resource_version": &claim.resource_version },
            "controller": Bson::Null,
        },
    );
    Ok(fields)
}
