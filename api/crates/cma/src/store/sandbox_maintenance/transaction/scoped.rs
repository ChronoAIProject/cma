use super::*;
use crate::store::agent_log_segments::transaction_scope::{CreditScope, StoreScope};
use crate::store::{
    agent_capacity_recovery::source::sandbox_uses_segments,
    agent_log_segments::transaction_scope::TransactionScope,
    sandbox_credit_admission_rules::rotation_needs_credit,
    sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause},
    sandbox_events::{event_id, read_event},
    sandbox_transactions::{
        atomic_update::{ActiveImageUpdate, PausedImageUpdate},
        ApplyError as LifecycleError,
    },
};
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::{store::SandboxStore, SandboxStatus};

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
    fn apply<'a>(
        self,
        store: &'a MongoSandboxStore,
        transaction: MaintenanceTransaction<'a>,
        request: &'a MaintenanceRequest,
        rotation_credit: Option<&'a CreditPreflight>,
    ) -> futures_util::future::BoxFuture<'a, Result<MaintenanceReceipt, ApplyError>> {
        match self.0 {
            Plan::Complete(r) => Box::pin(std::future::ready(Ok(*r))),
            Plan::Numbered(a) => Box::pin((*a).stage(store, transaction, request, rotation_credit)),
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
    apply_with_clock(
        store,
        request,
        session,
        None,
        IntegrityFailurePolicy::Quarantine,
        Some(mongodb::bson::DateTime::now().timestamp_millis()),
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
    apply_with_clock(store, request, session, sources, failure_policy, None).await
}

pub(in crate::store::sandbox_maintenance) async fn apply_with_clock(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    sources: Option<&CapturedActivities>,
    failure_policy: IntegrityFailurePolicy,
    admitted_at_ms: Option<i64>,
) -> Result<MaintenanceReceipt, ApplyError> {
    MaintenancePreparation {
        request,
        sources,
        failure_policy,
        admitted_at_ms,
    }
    .prepare(store, session)
    .await?
    .apply(
        store,
        MaintenanceTransaction::Joined(session),
        request,
        None,
    )
    .await
}

pub(in crate::store::sandbox_maintenance) async fn attempt(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    failure_policy: IntegrityFailurePolicy,
) -> Result<MaintenanceReceipt, ApplyError> {
    let capture_segments = matches!(request, MaintenanceRequest::Inactivity(_))
        && sandbox_uses_segments(store.logs(), request.sandbox_id()).await?;
    let rotation_credit = rotation_credit_preflight(store, request).await;
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(ApplyError::Driver)?;
    let sources = if capture_segments {
        Some(
            super::super::evidence::capture_activities(store, request.sandbox_id(), &mut scope)
                .await?,
        )
    } else {
        None
    };
    let admitted_at_ms = match request {
        MaintenanceRequest::Inactivity(_)
        | MaintenanceRequest::Rotation(_)
        | MaintenanceRequest::FleetRotation(_, _)
        | MaintenanceRequest::Custom(_)
        | MaintenanceRequest::RetainedTransition { .. } => Some(
            store
                .sandbox_phases("active")
                .server_time_ms()
                .await
                .map_err(ApplyError::Domain)?,
        ),
        _ => None,
    };
    let aligned = request.align_inactivity_clock(admitted_at_ms);
    let request = aligned.as_ref().unwrap_or(request);
    let preparation = MaintenancePreparation {
        request,
        sources: sources.as_ref(),
        failure_policy,
        admitted_at_ms,
    };
    scope
        .prepare_sandbox_maintenance(store, preparation)
        .await?
        .apply(
            store,
            MaintenanceTransaction::Scoped(scope),
            request,
            rotation_credit.as_ref(),
        )
        .await
}

// formal: blocked — Refresh the stored Sandbox owner for an image rotation on Active or Paused. | MongoDB | Read only requests with an image target and apply rotation_needs_credit to that target and the persisted status. | queued_image_rotation_checks_fresh_standing_and_replays_its_revive
async fn rotation_credit_preflight(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let target = request.image_update_target();
    target?;
    let parent = store.get_sandbox(request.sandbox_id()).await.ok()??;
    if !rotation_needs_credit(target, parent.status) {
        return None;
    }
    store
        .fresh_runtime_credit(&parent.owner)
        .await
        .ok()
        .flatten()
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
        rotation_credit: Option<&CreditPreflight>,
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
                let (session, sandbox, _) = super::super::stage_retained_pause_boxed(
                    store,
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
                    Some(admission.at_ms),
                )
                .await
                .map_err(lifecycle_error)?;
                (session, sandbox)
            }
            request if let Some(target) = request.image_update_target() => {
                stage_rotation(
                    store,
                    transaction,
                    current,
                    candidate,
                    target,
                    admission,
                    rotation_credit,
                )
                .await?
            }
            MaintenanceRequest::RetainedTransition { credit, .. } => {
                let lease = candidate
                    .in_flight_operation()
                    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
                let session = match transaction {
                    MaintenanceTransaction::Scoped(mut scope) => {
                        scope
                            .check_fresh_runtime_credit(store, current, credit.as_ref())
                            .await
                            .map_err(ApplyError::Driver)?
                            .map_err(ApplyError::Domain)?;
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
                            .check_fresh_runtime_credit(session, current, credit.as_ref())
                            .await
                            .map_err(ApplyError::Driver)?
                            .map_err(ApplyError::Domain)?;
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
    target: &str,
    admission: Admission,
    credit: Option<&CreditPreflight>,
) -> Result<(&'session mut ClientSession, Sandbox), ApplyError> {
    let mut scope = transaction.into_scope()?;
    scope
        .check_fresh_runtime_credit(store, current, credit)
        .await
        .map_err(ApplyError::Driver)?
        .map_err(ApplyError::Domain)?;
    let (session, sandbox) = match candidate.status {
        SandboxStatus::Rotating => {
            let (session, sandbox, _, _) = store
                .stage_active_image_update_with_evidence(
                    scope,
                    current,
                    ActiveImageUpdate {
                        request_id: &admission.id,
                        operation_id: &admission.id,
                        target_image: target,
                        owner_member: &admission.member,
                        owner_epoch: admission.epoch,
                        admitted_at_ms: admission.at_ms,
                        at: &candidate.updated_at,
                    },
                    Some(&candidate),
                )
                .await
                .map_err(lifecycle_error)?;
            (session, sandbox)
        }
        SandboxStatus::Reviving => {
            let session = scope.release();
            let first_leg_id = admission.operation_id(current, MajorOpKind::ReviveSandbox);
            let (sandbox, _, _) = store
                .stage_paused_image_update(
                    session,
                    current,
                    PausedImageUpdate {
                        request_id: &admission.id,
                        first_leg_id: &first_leg_id,
                        target_image: target,
                        owner_member: &admission.member,
                        owner_epoch: admission.epoch,
                        admitted_at_ms: admission.at_ms,
                        at: &candidate.updated_at,
                        evidence: Some(&candidate),
                    },
                )
                .await
                .map_err(lifecycle_error)?;
            (session, sandbox)
        }
        _ => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    };
    if sandbox.lifecycle.runtime_migration_admission.is_some()
        || sandbox.lifecycle.custom_runtime.is_some()
    {
        crate::store::work_schema::floor::retain_runtime_migration(store, session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    sandbox
        .validate()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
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
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn scoped_image_update_refuses_expired_clock_and_foreign_epoch() {
        use layer2_core::sandbox::store::SandboxEventStore;

        let (client, name, store) = database().await;
        let active = MongoSandboxStore::retained_pause_fixture_sandbox();
        store.create_sandbox(active.clone()).await.unwrap();
        let filter = doc! {"_id": active.id.as_str()};
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {"owner_epoch": 1_i64}})
            .await
            .unwrap();
        let baseline = store
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let events = store.sandbox_events(&active.id, 0, 100).await.unwrap();
        let image = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let at = layer2_core::now_rfc3339();
        let live = store
            .sandbox_phases(SandboxStatus::Active.as_str())
            .server_time_ms()
            .await
            .unwrap();
        for (epoch, observed) in [(1, 1), (2, live), (1, live)] {
            let mut session = client.start_session().await.unwrap();
            let scope = TransactionScope::start(&mut session).await.unwrap();
            let staged = store
                .stage_active_image_update_with_agents(
                    scope,
                    &active,
                    ActiveImageUpdate {
                        request_id: "fixture-custody",
                        operation_id: "fixture-custody",
                        target_image: image,
                        owner_member: "fixture-owner",
                        owner_epoch: epoch,
                        admitted_at_ms: observed,
                        at: &at,
                    },
                )
                .await;
            match (epoch, observed, staged) {
                (1, 1, Err(LifecycleError::Domain(SandboxStoreError::LifecycleBusy { .. })))
                | (2, _, Err(LifecycleError::Domain(SandboxStoreError::Conflict))) => {}
                (1, _, Ok((tx, rotating, lease, _))) => {
                    assert_eq!(rotating.status, SandboxStatus::Rotating);
                    assert_eq!(rotating.in_flight_operation(), Some(&lease));
                    let inside = store
                        .sandboxes
                        .find_one(filter.clone())
                        .session(tx)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(read_sandbox(&inside).unwrap(), rotating);
                }
                _ => panic!("unexpected outcome for owner epoch {epoch} and clock {observed}"),
            }
            session.abort_transaction().await.unwrap();
            assert_eq!(
                store.sandboxes.find_one(filter.clone()).await.unwrap(),
                Some(baseline.clone())
            );
            assert_eq!(
                store.sandbox_events(&active.id, 0, 100).await.unwrap(),
                events
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}
