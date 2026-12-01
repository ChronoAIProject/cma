use super::*;
use crate::store::{
    agent_capacity_recovery::source::sandbox_uses_segments,
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause},
    sandbox_events::{event_id, read_event},
    sandbox_transactions::{
        atomic_update::{ActiveImageUpdate, PausedImageUpdate},
        ApplyError as LifecycleError,
    },
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, SandboxStatus};
use mongodb::bson;

use super::guarded::{corrupt, write_under_lease};

pub(in crate::store) struct MaintenancePlan(Plan);

enum Plan {
    Complete(Box<MaintenanceReceipt>),
    Numbered(Box<NumberedAdmission>),
}

impl MaintenancePlan {
    pub(super) fn complete(receipt: MaintenanceReceipt) -> Self {
        Self(Plan::Complete(Box::new(receipt)))
    }

    pub(super) fn numbered(admission: NumberedAdmission) -> Self {
        Self(Plan::Numbered(Box::new(admission)))
    }

    pub(super) fn refused(sandbox: Sandbox, refusal: Refusal) -> Self {
        Self::complete(MaintenanceReceipt::refused(sandbox, refusal))
    }

    async fn apply(
        self,
        store: &MongoSandboxStore,
        transaction: MaintenanceTransaction<'_>,
        request: &MaintenanceRequest,
    ) -> Result<MaintenanceReceipt, ApplyError> {
        match self.0 {
            Plan::Complete(receipt) => Ok(*receipt),
            Plan::Numbered(admission) => admission.stage(store, transaction, request).await,
        }
    }
}

enum MaintenanceTransaction<'session> {
    Scoped(TransactionScope<'session>),
    Joined(&'session mut ClientSession),
}

impl<'session> MaintenanceTransaction<'session> {
    fn into_scope(self) -> Result<TransactionScope<'session>, ApplyError> {
        match self {
            Self::Scoped(scope) => Ok(scope),
            Self::Joined(_) => Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
                "maintenance admission requires its original transaction scope",
            ))),
        }
    }
}

#[cfg(test)]
pub(in crate::store::sandbox_maintenance) async fn apply(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
) -> Result<MaintenanceReceipt, ApplyError> {
    if store.sandbox_admission_routing().is_none() {
        let _ = store.install_sandbox_admission_routing_fixture();
    }
    apply_joined(
        store,
        request,
        session,
        IntegrityFailurePolicy::Quarantine,
        Ok(bson::DateTime::now().timestamp_millis()),
    )
    .await
}

pub(in crate::store::sandbox_maintenance) async fn apply_in_transaction(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    failure_policy: IntegrityFailurePolicy,
) -> Result<MaintenanceReceipt, ApplyError> {
    let admission_time = match request {
        MaintenanceRequest::RetainedTransition { admission_time, .. } => admission_time.clone(),
        _ => Err(SandboxStoreError::Conflict),
    };
    apply_joined(store, request, session, failure_policy, admission_time).await
}

async fn apply_joined(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    failure_policy: IntegrityFailurePolicy,
    admission_time: Result<i64, SandboxStoreError>,
) -> Result<MaintenanceReceipt, ApplyError> {
    MaintenancePreparation {
        request,
        sources: None,
        failure_policy,
        admission_time,
    }
    .prepare(store, session)
    .await?
    .apply(store, MaintenanceTransaction::Joined(session), request)
    .await
}

pub(in crate::store::sandbox_maintenance) async fn attempt(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    failure_policy: IntegrityFailurePolicy,
) -> Result<MaintenanceReceipt, ApplyError> {
    let admission_time = match request {
        MaintenanceRequest::Inactivity(_)
        | MaintenanceRequest::Rotation(_)
        | MaintenanceRequest::FleetRotation(..) => Admission::sample_time(store).await,
        MaintenanceRequest::RetainedTransition { admission_time, .. } => admission_time.clone(),
        _ => Err(SandboxStoreError::Conflict),
    };
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(ApplyError::Driver)?;
    let sources = if matches!(request, MaintenanceRequest::Inactivity(_))
        && sandbox_uses_segments(store, request.sandbox_id()).await?
    {
        Some(CapturedActivities::capture(store, request.sandbox_id(), &mut scope).await?)
    } else {
        None
    };
    let preparation = MaintenancePreparation {
        request,
        sources: sources.as_ref(),
        failure_policy,
        admission_time,
    };
    scope
        .prepare_sandbox_maintenance(store, preparation)
        .await?
        .apply(store, MaintenanceTransaction::Scoped(scope), request)
        .await
}

pub(super) struct NumberedAdmission {
    pub(super) current: Sandbox,
    pub(super) candidate: Sandbox,
    pub(super) last_seq: u64,
    pub(super) admission: Admission,
}

impl NumberedAdmission {
    async fn stage(
        self,
        store: &MongoSandboxStore,
        transaction: MaintenanceTransaction<'_>,
        request: &MaintenanceRequest,
    ) -> Result<MaintenanceReceipt, ApplyError> {
        let Self {
            ref current,
            candidate,
            last_seq,
            admission,
        } = self;
        let (session, sandbox) = match request {
            MaintenanceRequest::Inactivity(pause) => {
                let cause = if pause.cause.honours_keep_alive() {
                    RetainedPauseCause::Inactivity {
                        eligible_at: &pause.requested_at,
                    }
                } else {
                    RetainedPauseCause::SpendStop
                };
                let (session, sandbox, _) = store
                    .stage_retained_pause_with_agents(
                        transaction.into_scope()?,
                        current,
                        RetainedPause {
                            operation_id: &admission.id,
                            owner_member: &admission.member,
                            owner_epoch: admission.epoch,
                            at: &pause.requested_at,
                            cause,
                            notice: candidate.lifecycle.paused_notice,
                        },
                    )
                    .await
                    .map_err(lifecycle_error)?;
                (session, sandbox)
            }
            MaintenanceRequest::Rotation(rotation)
            | MaintenanceRequest::FleetRotation(rotation, _) => {
                stage_rotation(store, transaction, current, candidate, rotation, admission).await?
            }
            MaintenanceRequest::RetainedTransition { .. } => {
                let lease = candidate
                    .in_flight_operation()
                    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
                let session = match transaction {
                    MaintenanceTransaction::Scoped(mut scope) => {
                        scope
                            .stage_retained_runtime_transition(
                                store,
                                current,
                                &candidate,
                                lease,
                                admission.epoch,
                            )
                            .await
                            .map_err(lifecycle_error)?;
                        scope.release()
                    }
                    MaintenanceTransaction::Joined(session) => {
                        store
                            .stage_retained_runtime_transition(
                                session,
                                current,
                                &candidate,
                                lease,
                                admission.epoch,
                            )
                            .await
                            .map_err(lifecycle_error)?;
                        session
                    }
                };
                (session, candidate)
            }
            _ => unreachable!("only numbered maintenance admissions reach staging"),
        };
        let event_seq = last_seq
            .checked_add(1)
            .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
        let event_row = store
            .sandbox_events
            .find_one(doc! { "_id": event_id(&current.id, event_seq) })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
        let event = read_event(&event_row).map_err(ApplyError::Domain)?;
        if event.appended_at != sandbox.updated_at
            || event.kind
                != (layer2_core::sandbox::SandboxEventKind::StatusChanged {
                    from: current.status,
                    to: sandbox.status,
                })
        {
            return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
        }
        Ok(MaintenanceReceipt {
            sandbox,
            event: Some(event),
            outcome: SandboxMaintenanceOutcome::Scheduled,
            refusal: None,
            next_legacy_proof: None,
        })
    }
}

async fn stage_rotation<'session>(
    store: &MongoSandboxStore,
    transaction: MaintenanceTransaction<'session>,
    current: &Sandbox,
    candidate: Sandbox,
    rotation: &layer2_core::sandbox::store::SandboxImageRotationRequest,
    admission: Admission,
) -> Result<(&'session mut ClientSession, Sandbox), ApplyError> {
    let (session, mut sandbox, lease) = match candidate.status {
        SandboxStatus::Rotating => {
            let (session, sandbox, lease, _) = store
                .stage_active_image_update_with_agents(
                    transaction.into_scope()?,
                    current,
                    ActiveImageUpdate {
                        request_id: &admission.id,
                        operation_id: &admission.id,
                        target_image: &rotation.expected_runtime_version,
                        owner_member: &admission.member,
                        owner_epoch: admission.epoch,
                        admitted_at_ms: admission.at_ms,
                        at: &rotation.requested_at,
                    },
                )
                .await
                .map_err(lifecycle_error)?;
            (session, sandbox, lease)
        }
        SandboxStatus::Reviving => {
            let session = transaction.into_scope()?.release();
            let first_leg_id = admission.operation_id(current, MajorOpKind::ReviveSandbox);
            let (sandbox, lease, _) = store
                .stage_paused_image_update(
                    session,
                    current,
                    PausedImageUpdate {
                        request_id: &admission.id,
                        first_leg_id: &first_leg_id,
                        target_image: &rotation.expected_runtime_version,
                        owner_member: &admission.member,
                        owner_epoch: admission.epoch,
                        at: &rotation.requested_at,
                    },
                )
                .await
                .map_err(lifecycle_error)?;
            (session, sandbox, lease)
        }
        _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    };
    // The numbered writer owns the runtime generation, target and child fences.
    // Record the evidence-bound update request in its same transaction.
    sandbox.lifecycle.runtime_update = candidate.lifecycle.runtime_update;
    sandbox.lifecycle.runtime_migration_admission = candidate.lifecycle.runtime_migration_admission;
    if sandbox.status == SandboxStatus::Rotating {
        sandbox.lifecycle.home_recovery = candidate.lifecycle.home_recovery;
        sandbox.lifecycle.rollback_image = candidate.lifecycle.rollback_image;
    }
    if sandbox.lifecycle.runtime_migration_admission.is_some() {
        crate::store::work_schema::floor::retain_runtime_migration(store, session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    sandbox
        .validate()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    write_rotation_evidence(store, session, &sandbox, &lease, admission.epoch).await?;
    Ok((session, sandbox))
}

async fn write_rotation_evidence(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
    owner_epoch: u64,
) -> Result<(), ApplyError> {
    let lifecycle = bson::serialize_to_document(&sandbox.lifecycle)
        .map_err(|error| corrupt(error.to_string()))?;
    let epoch = signed(owner_epoch, "maintenance owner epoch").map_err(corrupt)?;
    let predicate = doc! {
        "owner": sandbox.owner.as_str(),
        "owner_epoch": epoch,
        "op_lease": bson::serialize_to_bson(lease).map_err(|error| corrupt(error.to_string()))?,
        "revision": signed(sandbox.revision, "maintenance admission revision").map_err(corrupt)?,
        "$expr": { "$and": [
            { "$in": [{ "$type": "$owner_epoch" }, ["int", "long"]] },
            { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
            { "$gt": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }] },
        ] },
    };
    let mut set = doc! {
        "document_schema_version": crate::store::work_schema::sandbox_version(sandbox),
    };
    let mut unset = bson::Document::new();
    let mut evidence = vec!["runtime_update", "runtime_migration_admission"];
    if sandbox.status == SandboxStatus::Rotating {
        evidence.push("home_recovery");
    }
    for field in evidence {
        let path = format!("record.lifecycle.{field}");
        match lifecycle.get(field) {
            Some(value) => {
                set.insert(path, value.clone());
            }
            None => {
                unset.insert(path, "");
            }
        }
    }
    let mutation = doc! { "$set": set, "$unset": unset };
    write_under_lease(store, session, sandbox, lease, predicate, mutation).await
}

fn lifecycle_error(error: LifecycleError) -> ApplyError {
    match error {
        LifecycleError::Domain(error) => ApplyError::Domain(error),
        LifecycleError::Driver(error) => ApplyError::Driver(error),
    }
}

#[cfg(test)]
#[path = "scoped_tests.rs"]
mod tests;
