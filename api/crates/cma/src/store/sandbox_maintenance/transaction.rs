use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    apply_image_rotation, apply_proved_inactivity_pause, apply_retained_runtime_abort,
    apply_retained_runtime_transition, owner_session_probe_required, SandboxMaintenanceApplication,
    SandboxMaintenanceOutcome, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, InactivityPauseRefusal as Refusal, Sandbox, SandboxEvent};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

use super::super::agent_log_integrity::{IntegrityFailurePolicy, TransactionLogError};
use super::super::sandbox_events::{
    append_in_transaction, validate_in_transaction, TransactionEventError,
};
use super::super::sandbox_mongo::{signed, unsigned, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::super::sandboxes::read_sandbox;
use super::evidence::{
    fence_live_agents, live_activities_with_sources, open_session, CapturedActivities,
    LogValidation,
};
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;

mod keep_alive;
mod request;
mod scoped;
use keep_alive::keep_alive_and_fence_policy;
use request::Admission;
pub(super) use request::MaintenanceRequest;
#[cfg(test)]
pub(super) use scoped::apply;
pub(in crate::store) use scoped::MaintenancePlan;
use scoped::NumberedAdmission;
pub(super) use scoped::{apply_with_clock, apply_with_sources, attempt};

pub(super) struct MaintenanceReceipt {
    pub(super) sandbox: Sandbox,
    pub(super) event: Option<SandboxEvent>,
    pub(super) outcome: SandboxMaintenanceOutcome,
    pub(super) refusal: Option<Refusal>,
    pub(super) next_legacy_proof: Option<Box<Agent>>,
}

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: &MaintenanceReceipt,
    snapshot_time: mongodb::bson::Timestamp,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    cma_core_store::sandbox_storage::maintenance_reconciliation::reconcile(
        store,
        &store.sandboxes,
        &mut session,
        &receipt.sandbox,
        receipt.event.as_ref(),
        read_sandbox,
        |store, event, session| {
            Box::pin(
                crate::store::sandbox_events::reconcile_event_with_snapshot_session(
                    store, event, session,
                ),
            )
        },
    )
    .await
}

impl MaintenanceReceipt {
    fn refused(sandbox: Sandbox, refusal: Refusal) -> Self {
        Self {
            sandbox,
            event: None,
            outcome: SandboxMaintenanceOutcome::NotEligible,
            refusal: Some(refusal),
            next_legacy_proof: None,
        }
    }
}

#[derive(Debug)]
pub(in crate::store) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

pub(in crate::store) struct MaintenancePreparation<'a> {
    request: &'a MaintenanceRequest,
    sources: Option<&'a CapturedActivities>,
    failure_policy: IntegrityFailurePolicy,
    admitted_at_ms: Option<i64>,
}

impl MaintenancePreparation<'_> {
    pub(in crate::store) async fn prepare(
        self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<MaintenancePlan, ApplyError> {
        prepare(
            store,
            self.request,
            session,
            self.sources,
            self.failure_policy,
            self.admitted_at_ms,
        )
        .await
    }
}

async fn prepare(
    store: &MongoSandboxStore,
    request: &MaintenanceRequest,
    session: &mut ClientSession,
    sources: Option<&CapturedActivities>,
    failure_policy: IntegrityFailurePolicy,
    admitted_at_ms: Option<i64>,
) -> Result<MaintenancePlan, ApplyError> {
    let document = store
        .sandboxes
        .find_one(doc! { "_id": request.sandbox_id().as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let current = read_sandbox(&document).map_err(ApplyError::Domain)?;
    // A platform stop overrides every keep-alive preference without reading
    // or changing it (decision 26); an inactivity pause honours them.
    let platform_stop = matches!(
        request,
        MaintenanceRequest::Inactivity(request) if !request.cause.honours_keep_alive()
    );
    if matches!(request, MaintenanceRequest::Inactivity(_))
        && !platform_stop
        && keep_alive_and_fence_policy(
            store,
            &current,
            matches!(request, MaintenanceRequest::Inactivity(request) if request.auto_pause_enabled),
            session,
        )
        .await?
    {
        return Ok(MaintenancePlan::refused(current, Refusal::AlwaysOn));
    }
    let last_seq = document
        .get_i64("last_seq")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|seq| unsigned(seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt))
        .map_err(ApplyError::Domain)?;
    let desktop_activity_fence = match document.get("desktop_activity_fence") {
        None => 0,
        Some(Bson::Int64(value)) => unsigned(*value, "desktop activity fence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
        Some(Bson::Int32(value)) => unsigned(i64::from(*value), "desktop activity fence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
        Some(_) => {
            return Err(ApplyError::Domain(SandboxStoreError::Corrupt(
                "desktop activity fence is not an integer".into(),
            )))
        }
    };
    if let MaintenanceRequest::Custom(admission) = request {
        if admission.is_replay(&current).map_err(ApplyError::Domain)? {
            return Ok(MaintenancePlan::complete(MaintenanceReceipt {
                sandbox: current,
                event: None,
                outcome: SandboxMaintenanceOutcome::AlreadyScheduled,
                refusal: None,
                next_legacy_proof: None,
            }));
        }
    }
    let agents = store
        .core()
        .load_sandbox_agents(&current.id, session, Read::find, read_agent)
        .await?;
    if let Some(basis) = request.basis() {
        super::custom_runtime::validate_admission(
            store, &document, &current, &agents, basis, session,
        )
        .await?;
    }
    let admission = Admission::observe(store, &document, &current, request, admitted_at_ms);
    let issue = |kind| {
        admission
            .as_ref()
            .map_err(Clone::clone)?
            .lease(&current, kind)
    };
    let mut inactivity_refusal = None;
    let application = match request {
        MaintenanceRequest::Inactivity(request) => {
            let bounded_legacy_log =
                store.bounded_inactivity_legacy_log && request.auto_pause_enabled && !platform_stop;
            if super::evidence::queued_control(store, &current.id, session).await? {
                return Ok(MaintenancePlan::refused(current, Refusal::PendingControl));
            }
            let mut certified = None;
            if bounded_legacy_log {
                if let Some(reason) =
                    super::evidence::legacy_log_budget::refusal(store, &agents, sources, session)
                        .await?
                {
                    match super::evidence::certified_legacy::capture(
                        store, &agents, sources, reason, session,
                    )
                    .await?
                    {
                        Ok(heads) => certified = Some(heads),
                        Err(unproven) => {
                            let mut receipt = MaintenanceReceipt::refused(current, unproven.reason);
                            receipt.next_legacy_proof = unproven.next_agent;
                            return Ok(MaintenancePlan::complete(receipt));
                        }
                    }
                }
            }
            let strict_sessions = store.strict_inactivity_session_evidence
                && request.auto_pause_enabled
                && !platform_stop;
            if strict_sessions {
                if let Some(refusal) = super::evidence::sessions::refusal(
                    store,
                    &current.id,
                    &request.requested_at,
                    session,
                )
                .await?
                {
                    return Ok(MaintenancePlan::refused(current, refusal));
                }
            }
            let activities = live_activities_with_sources(
                store,
                &agents,
                session,
                request.requested_at.as_str(),
                sources,
                LogValidation {
                    failure_policy,
                    certified_legacy: certified.as_ref(),
                    legacy_formats_checked: bounded_legacy_log,
                    use_recovery_activity: request.auto_pause_enabled && !platform_stop,
                },
                strict_sessions,
            )
            .await?;
            if owner_session_probe_required(strict_sessions, activities.len())
                && open_session(store, &current, &request.requested_at, session).await?
            {
                return Ok(MaintenancePlan::refused(current, Refusal::OpenSession));
            }
            let Some(workspaces) =
                super::evidence::idle_workspaces(store, &current, session).await?
            else {
                return Ok(MaintenancePlan::refused(
                    current,
                    Refusal::PendingWorkspaceWork,
                ));
            };
            let mut agentless_refusal = None;
            if activities.is_empty() {
                agentless_refusal = layer2_core::sandbox::agentless_idle_refusal(
                    &current,
                    &agents,
                    &workspaces,
                    &request.requested_at,
                    request.pause_after_seconds,
                );
                if agentless_refusal.is_none()
                    && !super::evidence::agent_commands_clear(store, &agents, session).await?
                {
                    agentless_refusal = Some(Refusal::PendingCommand);
                }
            }
            let application = apply_proved_inactivity_pause(
                &current,
                &activities,
                request,
                activities.is_empty() && agentless_refusal.is_none(),
                || issue(MajorOpKind::PauseSandbox),
            );
            if !platform_stop
                && matches!(
                    application,
                    Ok(SandboxMaintenanceApplication::Complete(
                        SandboxMaintenanceOutcome::NotEligible
                    ))
                )
            {
                inactivity_refusal =
                    agentless_refusal.or_else(|| request.evidence_refusal(&current, &activities));
            }
            application
        }
        MaintenanceRequest::Rotation(request) => {
            apply_image_rotation(&current, &agents, request, issue)
        }
        MaintenanceRequest::FleetRotation(request, basis) => {
            layer2_core::sandbox::store::apply_scoped_image_rotation(
                &current, &agents, request, basis, issue,
            )
        }
        MaintenanceRequest::Custom(admission) => {
            layer2_core::sandbox::store::apply_custom_runtime_migration(
                &current, &agents, admission, issue,
            )
        }
        MaintenanceRequest::RetainedTransition {
            request,
            requested_at,
            ..
        } => {
            if super::evidence::queued_control(store, &current.id, session).await?
                || !super::evidence::agent_commands_clear(store, &agents, session).await?
                || open_session(store, &current, requested_at, session).await?
            {
                return Ok(MaintenancePlan::refused(
                    current,
                    Refusal::EvidenceUnavailable,
                ));
            }
            apply_retained_runtime_transition(&current, &agents, request, requested_at, || {
                issue(MajorOpKind::ReviveSandbox)
            })
        }
        MaintenanceRequest::RetainedTransitionAbort {
            receipt,
            requested_at,
        } => {
            let Some(lease) = current.in_flight_operation() else {
                return Ok(MaintenancePlan::refused(
                    current,
                    Refusal::EvidenceUnavailable,
                ));
            };
            apply_retained_runtime_abort(&current, receipt, requested_at, lease)
        }
    }
    .map_err(ApplyError::Domain)?;
    let (expected_revision, sandbox, event) = match application {
        SandboxMaintenanceApplication::Complete(outcome) => {
            return Ok(MaintenancePlan::complete(MaintenanceReceipt {
                sandbox: current,
                event: None,
                outcome,
                refusal: inactivity_refusal,
                next_legacy_proof: None,
            }));
        }
        SandboxMaintenanceApplication::Persist {
            expected_revision,
            sandbox,
            event,
        } => (expected_revision, *sandbox, event),
    };
    if store
        .core()
        .legacy_reuse_blocks_quiescence(&current, &sandbox, session)
        .await
        .map_err(ApplyError::Driver)?
    {
        return Ok(MaintenancePlan::refused(
            current,
            Refusal::PendingLegacyReuse,
        ));
    }
    // The sweep's cached answer only proposes a pause. A lift or policy
    // change must conflict with the durable pause admission itself.
    if platform_stop
        && !super::super::budget::fence_stop(store, session)
            .await
            .map_err(|error| match error {
                super::super::agent_conversation_store::ApplyError::Domain(error) => {
                    ApplyError::Domain(error)
                }
                super::super::agent_conversation_store::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?
    {
        return Ok(MaintenancePlan::refused(current, Refusal::SpendStopLifted));
    }
    // Acquire the global settings write only for an eligible candidate, after
    // evidence reads. Snapshot isolation still conflicts with a policy change;
    // the shorter write hold avoids serializing unrelated discovery work.
    if let MaintenanceRequest::Inactivity(pause) = request {
        if pause.auto_pause_enabled && !platform_stop {
            if let Some(refusal) = super::policy_fence::fence(store, pause, session).await? {
                return Ok(MaintenancePlan::refused(current, refusal));
            }
        }
    }
    validate_in_transaction(store, &current.id, last_seq, session).await?;
    // Snapshot isolation needs actual writes to prevent a concurrent Agent turn
    // from committing after the evidence read without conflicting with admission.
    if matches!(
        request,
        MaintenanceRequest::Rotation(_)
            | MaintenanceRequest::FleetRotation(..)
            | MaintenanceRequest::Custom(_)
            | MaintenanceRequest::RetainedTransition { .. }
    ) {
        if !super::evidence::fence_idle_workspaces(store, &current, session).await? {
            return Ok(MaintenancePlan::refused(
                current,
                Refusal::PendingWorkspaceWork,
            ));
        }
        super::evidence::fence_agents(store, &agents, session).await?;
    } else {
        // Workspace evidence was fenced before planning. Terminal Agent rows
        // also fence command admission when the complete live set is empty.
        if agents.iter().any(|agent| agent.status.is_live()) {
            fence_live_agents(store, &agents, session).await?;
        } else {
            super::evidence::fence_agents(store, &agents, session).await?;
        }
    }
    if matches!(
        request,
        MaintenanceRequest::Inactivity(_)
            | MaintenanceRequest::Rotation(_)
            | MaintenanceRequest::FleetRotation(..)
            | MaintenanceRequest::Custom(_)
            | MaintenanceRequest::RetainedTransition { .. }
    ) {
        return Ok(MaintenancePlan::numbered(NumberedAdmission {
            current,
            candidate: sandbox,
            last_seq,
            admission: admission.map_err(ApplyError::Domain)?,
        }));
    }
    let mut revision_filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "revision": signed(expected_revision, "sandbox maintenance revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        "last_seq": signed(last_seq, "sandbox maintenance event sequence")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::SequenceConflict))?,
    };
    if !matches!(request, MaintenanceRequest::RetainedTransitionAbort { .. }) {
        return Err(ApplyError::Domain(SandboxStoreError::InvalidTransaction(
            "unguarded maintenance publication",
        )));
    }
    revision_filter =
        crate::store::work_claim_authority::without_ledger_maintenance(revision_filter);
    if desktop_activity_fence == 0 {
        revision_filter.insert(
            "$or",
            vec![
                Bson::Document(doc! { "desktop_activity_fence": 0_i64 }),
                Bson::Document(doc! { "desktop_activity_fence": { "$exists": false } }),
            ],
        );
    } else {
        revision_filter.insert(
            "desktop_activity_fence",
            signed(desktop_activity_fence, "desktop activity fence")
                .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
        );
    }
    if sandbox.lifecycle.custom_runtime.is_some()
        || sandbox.lifecycle.runtime_migration_admission.is_some()
    {
        crate::store::work_schema::floor::retain_runtime_migration(store, session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    match request::publish_retained_abort(
        store,
        session,
        &current,
        &document,
        &sandbox,
        revision_filter,
    )
    .await?
    {
        TransitionOutcome::Applied => {}
        TransitionOutcome::StaleFence => {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }
        TransitionOutcome::Superseded => {
            return Ok(MaintenancePlan::refused(
                current,
                Refusal::EvidenceUnavailable,
            ));
        }
    }
    crate::store::sandbox_usage::save::record_saved(store, session, &sandbox, expected_revision)
        .await?;
    let event = append_in_transaction(
        store,
        session,
        &current.id,
        request.requested_at().to_owned(),
        event,
    )
    .await?;
    Ok(MaintenancePlan::complete(MaintenanceReceipt {
        sandbox,
        event: Some(event),
        outcome: SandboxMaintenanceOutcome::Scheduled,
        refusal: None,
        next_legacy_proof: None,
    }))
}
