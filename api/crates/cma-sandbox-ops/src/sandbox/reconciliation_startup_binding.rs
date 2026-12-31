//! Retryable startup failures defer one binding while its authority stays fenced.

use std::time::{Duration, SystemTime};

use layer2_core::{
    agent_ownership::{ScopedCursor, WorkScope},
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{Page, PageRequest, ReconciliationSandbox},
        Sandbox, SandboxStatus, SandboxStoreError,
    },
    SandboxId,
};
use layer3_adapter::{
    binding_diagnostics::{measure, Stage},
    AdapterError, RuntimeStatus, SandboxAdapter,
};

use super::{
    reconciliation_loss_observation::{bound_store_step, same_startup_binding, STORE_STEP},
    reconciliation_startup_binding_rules::{
        startup_binding_route, startup_conflict_step, startup_inspection_effect,
        startup_native_refusal, startup_observed_lease_matches, startup_publication_effect,
        BindingInspection, BindingPublication, BindingRoute, InspectionEffect, NativeBindingRead,
        NativeRefusal, Publication,
    },
    reconciliation_startup_inspection::inspect_retained_binding,
};
use crate::{
    reconciliation_binding_holds::{BindingAttempt, BindingHolds},
    reconciliation_diagnostics as diagnostics, reconciliation_transient as transient,
    rules::replaced_process_proved,
};

pub use super::reconciliation_startup_binding_rules::BindingStep;

const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(5);

/// The observed values shared by the binding publisher and runtime-loss repair.
#[derive(Clone, Copy)]
pub struct ObservedBinding<'a> {
    pub sandbox: &'a Sandbox,
    pub lease: Option<&'a ActiveOpLease>,
    pub generation: u64,
    pub status: &'a RuntimeStatus,
    pub observed_at: SystemTime,
}

#[async_trait::async_trait]
pub trait StartupBindingPort: Send + Sync {
    fn current(&self) -> bool;

    async fn discover(
        &self,
        scope: &WorkScope<'_>,
        request: &ScopedCursor<PageRequest>,
    ) -> Result<Page<Sandbox>, SandboxStoreError>;

    async fn resume_revive(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError>;

    async fn admit_revive(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<bool, SandboxStoreError>;

    async fn observed_lease(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError>;

    async fn durable_binding(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError>;

    async fn recover_missing(
        &self,
        scope: &WorkScope<'_>,
        observation: ObservedBinding<'_>,
    ) -> Result<bool, SandboxStoreError>;

    async fn publish(
        &self,
        scope: &WorkScope<'_>,
        observation: ObservedBinding<'_>,
    ) -> Result<Publication, SandboxStoreError>;

    fn wake_sandbox(&self, id: &SandboxId);
}

// formal: blocked — Completing an active hold or retiring its original alias set is a local hold-map effect. | reconciliation_loss::startup_binding_attempt_uses_original_row_and_fenced_lease
fn settle_hold(
    holds: &BindingHolds,
    retire: Option<&Sandbox>,
    hold: &mut Option<BindingAttempt<'_>>,
) -> BindingStep {
    if let Some(hold) = hold.take() {
        hold.complete();
    } else if let Some(sandbox) = retire {
        holds.retire_obsolete(sandbox);
    }
    BindingStep::Settled
}

// formal: blocked — Drive the original clock, provider and scoped store effects using startup_binding_route, startup_conflict_step, startup_inspection_effect, startup_observed_lease_matches and startup_publication_effect. | reconciliation_loss::startup_binding_attempt_uses_original_row_and_fenced_lease
pub async fn recover_binding_attempt<'a>(
    adapter: &dyn SandboxAdapter,
    holds: &'a BindingHolds,
    deployment_id: &str,
    scope: &WorkScope<'_>,
    port: &dyn StartupBindingPort,
    sandbox: &Sandbox,
    hold: &mut Option<BindingAttempt<'a>>,
) -> Result<BindingStep, SandboxStoreError> {
    if !port.current() {
        return Ok(BindingStep::AuthorityLost);
    }
    match startup_binding_route(
        sandbox.status,
        sandbox.runtime.is_some(),
        sandbox.operation_lease().map(|lease| lease.op_kind),
    ) {
        BindingRoute::ResumeRevive => {
            let ok = port.resume_revive(scope, sandbox).await?;
            return Ok(if ok {
                settle_hold(holds, Some(sandbox), hold)
            } else {
                BindingStep::AuthorityLost
            });
        }
        BindingRoute::AdmitRevive => {
            bound_store_step(
                STORE_STEP,
                "startup lost Revive admission",
                port.admit_revive(scope, sandbox),
            )
            .await?;
            return Ok(if port.current() {
                settle_hold(holds, Some(sandbox), hold)
            } else {
                BindingStep::AuthorityLost
            });
        }
        BindingRoute::RetireHold => {
            return Ok(settle_hold(holds, Some(sandbox), hold));
        }
        BindingRoute::KeepImageHold => {
            return Ok(settle_hold(holds, None, hold));
        }
        BindingRoute::Inspect => {}
    }
    if hold.is_none() {
        let Some(started) = holds.begin(sandbox, &[]) else {
            return Ok(BindingStep::Settled);
        };
        *hold = Some(started);
    }
    let Some(generation) = sandbox
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.provision_generation)
    else {
        // Older or incomplete rows remain protected until the provider can
        // establish exact lineage independently of this page.
        hold.take().unwrap().refused();
        return Ok(BindingStep::Settled);
    };
    let lease = match bound_store_step(
        STORE_STEP,
        "startup binding lease read",
        port.observed_lease(scope, sandbox),
    )
    .await
    {
        Ok(lease) => lease,
        Err(SandboxStoreError::Conflict) => {
            return Ok(startup_conflict_step(port.current(), false))
        }
        Err(error) => return Err(error),
    };
    if !port.current() {
        return Ok(BindingStep::AuthorityLost);
    }
    let observed_at = SystemTime::now();
    let observed = tokio::time::timeout(
        OBSERVATION_TIMEOUT,
        transient::classify(inspect_retained_binding(
            adapter,
            holds,
            sandbox,
            deployment_id,
            generation,
            |error| binding_error(port, sandbox, error),
        )),
    )
    .await;
    let (inspection, failure) = match observed {
        Ok(observed) => observed,
        Err(_) => {
            hold.take().unwrap().unavailable();
            return Err(SandboxStoreError::Unavailable(
                "startup binding observation deadline exceeded".into(),
            ));
        }
    };
    let outcome = match &inspection {
        Ok(Some(inspection)) if inspection.status.is_some() => BindingInspection::WithStatus,
        Ok(Some(_)) => BindingInspection::WithoutStatus,
        Ok(None) => BindingInspection::Missing,
        Err(SandboxStoreError::Conflict) => BindingInspection::Conflict,
        Err(SandboxStoreError::Unavailable(_)) => BindingInspection::Unavailable,
        Err(_) => BindingInspection::OtherError,
    };
    let status = match startup_inspection_effect(outcome, failure) {
        InspectionEffect::Proceed => inspection?.and_then(|inspection| inspection.status),
        InspectionEffect::Unavailable => {
            hold.take().unwrap().unavailable();
            return Err(SandboxStoreError::Unavailable(
                "startup binding observation is unavailable".into(),
            ));
        }
        InspectionEffect::Raced => {
            hold.take().unwrap().raced();
            return Ok(BindingStep::Settled);
        }
        InspectionEffect::Refused => {
            hold.take().unwrap().refused();
            return Ok(BindingStep::Settled);
        }
        InspectionEffect::Propagate => return inspection.map(|_| BindingStep::Settled),
    };
    let status = status
        .as_ref()
        .expect("qualified inspection carries process status");
    if !port.current() {
        return Ok(BindingStep::AuthorityLost);
    }
    let observation = ObservedBinding {
        sandbox,
        lease: lease.as_ref(),
        generation,
        status,
        observed_at,
    };
    let active = sandbox.status == SandboxStatus::Active;
    let process_matches = if active {
        sandbox.runtime_process_matches(status).ok()
    } else {
        None
    };
    if replaced_process_proved(active, process_matches) {
        if !startup_observed_lease_matches(sandbox.operation_lease(), lease.as_ref()) {
            return Ok(startup_conflict_step(port.current(), false));
        }
        // A healthy binding does not carry the runtime-loss transaction on its worker stack.
        return Box::pin(recover_replaced_process(
            holds,
            scope,
            port,
            observation,
            hold,
        ))
        .await;
    }
    let publication = match port.publish(scope, observation).await {
        Ok(publication) => publication,
        Err(SandboxStoreError::Conflict) => return Ok(startup_conflict_step(port.current(), true)),
        Err(error) => return Err(error),
    };
    if !port.current() {
        return Ok(BindingStep::AuthorityLost);
    }
    match startup_publication_effect(publication) {
        BindingPublication::WakeAndSettle => {
            port.wake_sandbox(&sandbox.id);
            Ok(settle_hold(holds, None, hold))
        }
        BindingPublication::Settle => Ok(settle_hold(holds, None, hold)),
        BindingPublication::Conflict => Ok(startup_conflict_step(port.current(), true)),
    }
}

// formal: blocked — Recheck the sampled placement around the existing fenced loss recovery and wake only after its accepted result. startup_conflict_step retains conflict provenance. | reconciliation_loss::startup_binding_attempt_uses_original_row_and_fenced_lease
async fn recover_replaced_process<'a>(
    holds: &'a BindingHolds,
    scope: &WorkScope<'_>,
    port: &dyn StartupBindingPort,
    observation: ObservedBinding<'_>,
    hold: &mut Option<BindingAttempt<'a>>,
) -> Result<BindingStep, SandboxStoreError> {
    let ObservedBinding {
        sandbox, status, ..
    } = observation;
    if !port.current() {
        return Ok(BindingStep::AuthorityLost);
    }
    match port.recover_missing(scope, observation).await {
        Ok(true) if port.current() => {}
        Ok(true) => return Ok(BindingStep::AuthorityLost),
        Ok(false) | Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => {
            return Ok(startup_conflict_step(port.current(), true));
        }
        Err(error) => return Err(error),
    }
    tracing::warn!(
        sandbox_id = %sandbox.id,
        recorded_boot_id = sandbox
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.boot_id.as_deref())
            .unwrap_or_default(),
        observed_boot_id = %status.boot_id,
        "bound runtime process was replaced; runtime loss recovery scheduled"
    );
    port.wake_sandbox(&sandbox.id);
    Ok(settle_hold(holds, None, hold))
}

// formal: blocked — Read durable custody after native Home refusal and use startup_native_refusal and same_startup_binding before classifying the original provider error. | reconciliation_loss::startup_native_refusal_uses_the_original_durable_revision
async fn binding_error(
    port: &dyn StartupBindingPort,
    sandbox: &Sandbox,
    error: AdapterError,
) -> SandboxStoreError {
    if error.is_native_home_identity_refusal() {
        let current = match measure(
            Stage::DurableRead,
            port.durable_binding(&sandbox.id),
            diagnostics::store_outcome,
        )
        .await
        {
            Ok(current) => current,
            Err(error) => return error,
        };
        let read = match &current {
            ReconciliationSandbox::Quarantined => NativeBindingRead::Quarantined,
            ReconciliationSandbox::Missing => NativeBindingRead::Missing,
            ReconciliationSandbox::Present(row) => NativeBindingRead::Present(row.revision),
        };
        match startup_native_refusal(sandbox.revision, read) {
            NativeRefusal::Conflict => return SandboxStoreError::Conflict,
            NativeRefusal::CompareRetainedBinding => {
                let ReconciliationSandbox::Present(row) = current else {
                    unreachable!("comparison requires a present durable binding");
                };
                if !same_startup_binding(sandbox, &row) {
                    return SandboxStoreError::Conflict;
                }
            }
            NativeRefusal::KeepProviderRefusal => {}
        }
        return transient::native_home_identity(error);
    }
    transient::provider_error(error)
}
