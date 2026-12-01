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
use layer2_core::sandbox::SandboxStatus;
use mongodb::bson;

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
    apply_with_sources(
        store,
        request,
        session,
        None,
        IntegrityFailurePolicy::Quarantine,
    )
    .await
}

pub(in crate::store::sandbox_maintenance) async fn apply_with_sources(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    sources: Option<&CapturedActivities>,
    failure_policy: IntegrityFailurePolicy,
) -> Result<MaintenanceReceipt, ApplyError> {
    MaintenancePreparation {
        request,
        sources,
        failure_policy,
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
    let fields = sandbox_replacement_fields(&sandbox).map_err(ApplyError::Domain)?;
    let exact_lease = bson::serialize_to_bson(&lease)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let result = store
        .sandboxes
        .update_one(
            doc! {
                "_id": sandbox.id.as_str(), "status": sandbox.status.as_str(),
                "op_lease": exact_lease,
                "revision": signed(sandbox.revision, "maintenance admission revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
            },
            crate::store::work_lease_update::replacement(fields),
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if result.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok((session, sandbox))
}

fn lifecycle_error(error: LifecycleError) -> ApplyError {
    match error {
        LifecycleError::Domain(error) => ApplyError::Domain(error),
        LifecycleError::Driver(error) => ApplyError::Driver(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        sandbox_maintenance::mongo_integration_tests::database,
        sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
            active_pause_fixture, assert_parked_cohort,
        },
    };
    use layer2_core::sandbox::store::{
        AgentStore, InactivityPauseCause, SandboxInactivityPauseRequest, SandboxMaintenanceStore,
        SandboxStore,
    };
    use layer2_core::sandbox::AgentStatus;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn inactivity_parks_segmented_agents_in_the_evidence_transaction() {
        let (client, name, store) = database().await;
        store.install_sandbox_admission_routing_fixture().unwrap();
        let (parent, agents) = active_pause_fixture(&store, "scoped_maintenance").await;
        let request = SandboxInactivityPauseRequest {
            sandbox_id: parent.id.clone(),
            requested_at: "2026-12-01T12:00:00Z".into(),
            pause_after_seconds: 900,
            auto_pause_enabled: false,
            expected_policy_revision: None,
            cause: InactivityPauseCause::Inactivity,
        };
        let mut session = client.start_session().await.unwrap();
        let staged = attempt(
            &store,
            &MaintenanceRequest::Inactivity(request.clone()),
            &mut session,
            IntegrityFailurePolicy::ReportOnly,
        )
        .await
        .unwrap();
        assert_eq!(staged.outcome, SandboxMaintenanceOutcome::Scheduled);
        assert_eq!(staged.sandbox.status, SandboxStatus::Pausing);
        let lease = staged.sandbox.in_flight_operation().unwrap();
        for agent in &agents {
            let row = store
                .agents
                .find_one(doc! { "_id": agent.id.as_str() })
                .session(&mut session)
                .await
                .unwrap()
                .unwrap();
            let parked = crate::store::agents::read_agent(&row).unwrap();
            assert_eq!(parked.status, AgentStatus::Paused);
            assert_eq!(parked.operation_lease().unwrap().op_id, lease.op_id);
            assert_eq!(
                store.get_agent(&agent.id).await.unwrap().as_ref(),
                Some(agent)
            );
        }
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap().as_ref(),
            Some(&parent)
        );
        session.abort_transaction().await.unwrap();

        assert_eq!(
            store
                .schedule_inactivity_pause(request.clone())
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::Scheduled,
        );
        let paused = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let lease = paused.in_flight_operation().unwrap();
        assert_parked_cohort(&store, &agents, lease).await;
        assert_eq!(
            store.schedule_inactivity_pause(request).await.unwrap(),
            SandboxMaintenanceOutcome::AlreadyScheduled,
        );
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(paused));
        client.database(&name).drop().await.unwrap();
    }
}
