use super::super::sandbox_mongo::MongoSandboxStore;
use super::super::{resource_access, sandbox_events, sandboxes};
use super::atomic_pause_revive::{conflict, corrupt, guarded_error, numeric_matches};
use super::{preparation, records, ApplyError, Change};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_credit_admission_rules::control_credit_target;
use crate::store::sandbox_mongo::signed;
use crate::store::sandbox_transactions::ApplyError as RetainedApplyError;
use cma_core_store::credit_standing::CreditPreflight;
use cma_core_store::guarded::lifecycle_admission_filter;
use cma_core_store::sandbox_control_storage::authority::{self, ControlProof, ResourceSteps};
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
    attempt: Option<&str>,
    session: &mut ClientSession,
) -> Result<SandboxControlRecord, ApplyError> {
    let mut scope = TransactionScope::start(session).await?;
    let record = match change {
        Change::Reserve(record, proof, new_commitment, credit) => {
            return reserve(
                store,
                record,
                proof,
                *new_commitment,
                *credit,
                scope.release(),
            )
            .await;
        }
        Change::Reject(record, _) | Change::Apply(record, _, _) => *record,
    };
    require_queued(store, record, attempt, &mut scope).await?;
    let at = layer2_core::now_rfc3339();
    let next = match change {
        Change::Reject(_, reason) => record.rejected(*reason, &at)?,
        Change::Apply(_, proof, credit) => {
            let current = prove(store, record, proof, scope.session()).await?;
            if let Some(reason) = record.execution_refusal(&current, &at)? {
                record.rejected(reason, &at)?
            } else {
                stage_control(store, scope, record, proof, &current, &at, *credit).await?
            }
        }
        Change::Reserve(..) => unreachable!(),
    };
    next.validate()?;
    let replaced = store
        .sandbox_controls
        .replace_one(
            preparation::held(&record.envelope.command_id, attempt),
            records::document(&next)?,
        )
        .session(session)
        .await?;
    if replaced.matched_count != 1 {
        return Err(SandboxControlError::Conflict.into());
    }
    Ok(next)
}

async fn stage_control(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'_>,
    record: &SandboxControlRecord,
    proof: &SandboxControlAuthorization,
    current: &Sandbox,
    at: &str,
    credit: Option<&CreditPreflight>,
) -> Result<SandboxControlRecord, ApplyError> {
    use layer2_core::sandbox::store::{
        SandboxLifecycleCommand, SandboxLifecycleCommandDisposition as Disposition,
        SandboxLifecycleCommandResult,
    };
    let (revision, disposition) = match record.envelope.command {
        SandboxControl::Pause | SandboxControl::Revive => {
            let command = match record.envelope.command {
                SandboxControl::Pause => SandboxLifecycleCommand::pause(
                    current.id.clone(),
                    current.owner.clone(),
                    at.into(),
                    None,
                ),
                _ => SandboxLifecycleCommand::revive(
                    current.id.clone(),
                    current.owner.clone(),
                    at.into(),
                    layer2_core::sandbox::SandboxReviveCause::ExplicitRequest,
                ),
            };
            let result = match store
                .stage_owner_lifecycle_command(scope, current, record, &command, credit)
                .await
            {
                Ok(result) => result,
                Err(RetainedApplyError::Domain(SandboxStoreError::CreditRestricted)) => {
                    return Ok(record.rejected(SandboxControlFailure::NotEligible, at)?);
                }
                Err(error) => return Err(lifecycle_error(error)),
            };
            let SandboxLifecycleCommandResult::Accepted(outcome) = result else {
                return Ok(record.rejected(SandboxControlFailure::NotEligible, at)?);
            };
            let disposition = match outcome.disposition {
                Disposition::Scheduled => SandboxControlDisposition::Scheduled,
                Disposition::AlreadyScheduled => SandboxControlDisposition::AlreadyScheduled,
                Disposition::AlreadySatisfied => SandboxControlDisposition::AlreadySatisfied,
            };
            (outcome.sandbox.revision, disposition)
        }
        SandboxControl::Retire
            if matches!(
                current.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            ) =>
        {
            (
                current.revision,
                SandboxControlDisposition::AlreadySatisfied,
            )
        }
        SandboxControl::Retire => {
            let request = crate::sandbox::native_retire::RetireRequest {
                sandbox_id: &current.id,
                owner: &current.owner,
                op_id: record.envelope.command_id.as_str(),
                member: store
                    .agent_manager_instance()
                    .ok_or(SandboxControlError::Unavailable)?,
                now_ms: bson::DateTime::parse_rfc3339_str(at)
                    .map_err(|_| SandboxControlError::Corrupt)?
                    .timestamp_millis(),
            };
            let (_, retiring) = Box::pin(
                crate::store::sandbox_transactions::atomic_retire::seal_in_transaction_with_sandbox(
                    store, &mut scope, &request, true,
                ),
            )
            .await
            .map_err(lifecycle_error)?;
            (retiring.revision, SandboxControlDisposition::Scheduled)
        }
    };
    let mut next = record.clone();
    next.revision = 2;
    next.status = SandboxControlStatus::Applied {
        at: at.into(),
        sandbox_revision: revision,
        disposition,
    };
    next.execution_audit = Some(proof.audit().map_err(|_| SandboxControlError::Conflict)?);
    Ok(next)
}

fn lifecycle_error(error: RetainedApplyError) -> ApplyError {
    match error {
        RetainedApplyError::Driver(error) => ApplyError::Driver(error),
        RetainedApplyError::Domain(SandboxStoreError::Unavailable(_)) => {
            SandboxControlError::Unavailable.into()
        }
        RetainedApplyError::Domain(
            SandboxStoreError::Corrupt(_) | SandboxStoreError::InvalidTransaction(_),
        ) => SandboxControlError::Corrupt.into(),
        RetainedApplyError::Domain(_) => SandboxControlError::Conflict.into(),
    }
}

// formal: no decision — The core store proves the authority. This only lends it the resource reads and fences of this store.
async fn prove(
    store: &MongoSandboxStore,
    record: &SandboxControlRecord,
    proof: &SandboxControlAuthorization,
    session: &mut ClientSession,
) -> Result<Sandbox, ApplyError> {
    let proof = ControlProof {
        authorization: proof,
        request: SandboxControlAuthorization::envelope,
        permits: |proof, resource| proof.validate_snapshot(resource).is_ok(),
    };
    let steps = ResourceSteps {
        read: |store, target, session| {
            Box::pin(async move {
                let read = resource_access::read_execution_snapshot(store, target, session).await;
                read.map_err(ApplyError::from)
            })
        },
        fence: |store, resource, session| {
            Box::pin(async move {
                let fenced = resource_access::fence_lineage(store, resource, session).await;
                fenced.map_err(ApplyError::from)
            })
        },
    };
    authority::prove(store, record, proof, steps, session).await
}

// formal: blocked — Reserve one replay-safe Sandbox command under the authorized snapshot. | MongoDB driver | Apply control_credit_target to the same-session command and parent status before a new insertion. | durable_revive_reservation_checks_fresh_credit_after_exact_replay
async fn reserve(
    store: &MongoSandboxStore,
    record: &SandboxControlRecord,
    proof: &SandboxControlAuthorization,
    new_commitment: Result<(), layer2_core::admission::AdmissionRefusal>,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<SandboxControlRecord, ApplyError> {
    record.validate()?;
    if !record.queued() || proof.envelope() != &record.envelope {
        return Err(SandboxControlError::Invalid.into());
    }
    if record.admission_audit != proof.audit().map_err(|_| SandboxControlError::Conflict)? {
        return Err(SandboxControlError::Conflict.into());
    }
    let current = prove(store, record, proof, session).await?;
    if let Some(previous) = store
        .sandbox_controls
        .find_one(doc! { "scope": record.envelope.scope(), "key_sha256": &record.key_sha256 })
        .session(&mut *session)
        .await?
    {
        return Ok(record.replay(records::read(&previous)?)?);
    }
    new_commitment.map_err(SandboxControlError::from)?;
    if record.envelope.expected_revision != current.revision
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
    let parent = &snapshot.lineage.sandbox;
    if control_credit_target(record.envelope.command, parent.status) {
        store
            .check_fresh_runtime_credit(session, parent, credit)
            .await?
            .map_err(|error| match error {
                SandboxStoreError::CreditRestricted => SandboxControlError::CreditRestricted,
                _ => SandboxControlError::Unavailable,
            })?;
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
    attempt: Option<&str>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    expected.validate()?;
    if !expected.queued() {
        return Err(SandboxControlError::Conflict.into());
    }
    let actual = scope
        .find_one(
            &store.sandbox_controls,
            preparation::held(&expected.envelope.command_id, attempt),
        )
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
        let reset = super::atomic_pause_revive::RETAINED_OPERATION_RESET_FIELDS
            .iter()
            .map(|field| (field.to_string(), Bson::String(String::new())))
            .collect::<Document>();
        let advanced = self
            .sandboxes
            .update_one(
                crate::store::work_schema::query(predicate),
                doc! {
                    "$set": fields,
                    "$unset": reset,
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
        .and_then(|home| home.retained_native_claim())
        .ok_or_else(conflict)?;
    let shard_id = i32::from(layer2_core::sandbox_shard_id(next.id.as_str()));
    if row
        .get("shard_id")
        .is_some_and(|value| value != &Bson::Null && !numeric_matches(value, i64::from(shard_id)))
    {
        return Err(corrupt("Sandbox shard disagrees with its identity".into()));
    }
    let epoch = signed(owner_epoch, "owner epoch").map_err(corrupt)?;
    let stored = row.get("owner_epoch");
    let pending =
        next.status == SandboxStatus::Reviving && matches!(stored, None | Some(Bson::Null));
    if !pending
        && (epoch == 0
            || stored.is_some_and(|value| {
                let historical_absence = value == &Bson::Null
                    && row.get("op_lease").is_none_or(|lease| lease == &Bson::Null);
                !historical_absence && !numeric_matches(value, epoch)
            }))
    {
        return Err(conflict());
    }
    let mut fields =
        sandboxes::sandbox_replacement_fields(next).map_err(RetainedApplyError::Domain)?;
    fields.insert("shard_id", shard_id);
    if pending {
        fields.insert("owner_epoch", Bson::Null);
    } else {
        fields.insert("owner_epoch", epoch);
    }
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
