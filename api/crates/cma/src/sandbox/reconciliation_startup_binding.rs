//! Retryable startup failures defer one binding while its authority stays fenced.
use super::super::binding_holds::BindingAttempt;
use super::super::{diagnostics, provider_error, transient, SandboxReconciler};
#[cfg(test)]
use super::Publication;
use super::{bound_store_step, BindingObservation, ScopedBindingStore, STORE_STEP};
#[cfg(test)]
use crate::sandbox::reconciliation::binding_observation::MongoBindingPublisher;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use cma_sandbox_ops::sandbox::reconciliation_startup_binding_rules::{
    startup_binding_route, startup_inspection_effect, startup_inspection_generation,
    startup_inspection_matches, startup_observed_lease_matches, startup_publication_effect,
    BindingInspection, BindingPublication, BindingRoute, InspectionEffect,
};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::ReconciliationSandbox;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use layer3_adapter::binding_diagnostics::{measure, Stage};
use layer3_adapter::{RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime};

const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) enum BindingStep {
    Settled,
    AuthorityLost,
    RevisionConflict { from_publication: bool },
}

fn settle_hold(
    holds: &super::super::binding_holds::BindingHolds,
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

fn conflict_step(current: &(impl Fn() -> bool + Sync), from_publication: bool) -> BindingStep {
    if current() {
        BindingStep::RevisionConflict { from_publication }
    } else {
        BindingStep::AuthorityLost
    }
}

impl SandboxReconciler {
    pub(super) async fn recover_binding_attempt<'a>(
        &'a self,
        scope: &WorkScope<'_>,
        publisher: &dyn ScopedBindingStore,
        sandbox: &Sandbox,
        current: &(impl Fn() -> bool + Sync),
        hold: &mut Option<BindingAttempt<'a>>,
    ) -> Result<BindingStep, SandboxStoreError> {
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        match startup_binding_route(
            sandbox.status,
            sandbox.runtime.is_some(),
            sandbox.operation_lease().map(|lease| lease.op_kind),
        ) {
            BindingRoute::ResumeRevive => {
                let ok =
                    Box::pin(self.reconcile_dispatched_revive(scope, sandbox, current)).await?;
                return Ok(if ok {
                    settle_hold(&self.binding_holds, Some(sandbox), hold)
                } else {
                    BindingStep::AuthorityLost
                });
            }
            BindingRoute::AdmitRevive => {
                bound_store_step(
                    STORE_STEP,
                    "startup lost Revive admission",
                    self.store.recover_lost_revive(sandbox, scope),
                )
                .await?;
                return Ok(if current() {
                    settle_hold(&self.binding_holds, Some(sandbox), hold)
                } else {
                    BindingStep::AuthorityLost
                });
            }
            BindingRoute::RetireHold => {
                return Ok(settle_hold(&self.binding_holds, Some(sandbox), hold));
            }
            BindingRoute::KeepImageHold => {
                return Ok(settle_hold(&self.binding_holds, None, hold));
            }
            BindingRoute::Inspect => {}
        }
        if hold.is_none() {
            let Some(started) = self.binding_holds.begin(sandbox, &[]) else {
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
            publisher.observed_lease(scope, sandbox),
        )
        .await
        {
            Ok(lease) => lease,
            Err(SandboxStoreError::Conflict) => return Ok(conflict_step(current, false)),
            Err(error) => return Err(error),
        };
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        let observed_at = SystemTime::now();
        let observed = tokio::time::timeout(
            OBSERVATION_TIMEOUT,
            transient::classify(self.inspect_retained_binding(sandbox, generation)),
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
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        let observation = BindingObservation {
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
        if cma_sandbox_ops::rules::replaced_process_proved(active, process_matches) {
            if !startup_observed_lease_matches(sandbox.operation_lease(), lease.as_ref()) {
                return Ok(conflict_step(current, false));
            }
            // A healthy binding does not carry the runtime-loss transaction on its worker stack.
            return Box::pin(self.recover_replaced_process(
                scope,
                publisher,
                observation,
                current,
                hold,
            ))
            .await;
        }
        let publication = match publisher.publish_binding(scope, observation).await {
            Ok(publication) => publication,
            Err(SandboxStoreError::Conflict) => return Ok(conflict_step(current, true)),
            Err(error) => return Err(error),
        };
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        match startup_publication_effect(publication) {
            BindingPublication::WakeAndSettle => {
                publisher.wake_sandbox(&sandbox.id);
                Ok(settle_hold(&self.binding_holds, None, hold))
            }
            BindingPublication::Settle => Ok(settle_hold(&self.binding_holds, None, hold)),
            BindingPublication::Conflict => Ok(conflict_step(current, true)),
        }
    }

    /// Record the different boot through the retained-home loss transaction.
    async fn recover_replaced_process<'a>(
        &'a self,
        scope: &WorkScope<'_>,
        publisher: &dyn ScopedBindingStore,
        observation: BindingObservation<'_>,
        current: &(impl Fn() -> bool + Sync),
        hold: &mut Option<BindingAttempt<'a>>,
    ) -> Result<BindingStep, SandboxStoreError> {
        let BindingObservation {
            sandbox, status, ..
        } = observation;
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        match self.recover_missing(observation, scope).await {
            Ok(true) if current() => {}
            Ok(true) => return Ok(BindingStep::AuthorityLost),
            Ok(false) | Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => {
                return Ok(conflict_step(current, true));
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
        publisher.wake_sandbox(&sandbox.id);
        Ok(settle_hold(&self.binding_holds, None, hold))
    }

    /// Inspect the exact retained binding. Placement and a provider observation
    /// are independent evidence. Publication must recheck both.
    pub(in crate::sandbox::reconciliation) async fn inspect_retained_binding(
        &self,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<Option<RuntimeInspection>, SandboxStoreError> {
        let Some(binding) = sandbox.runtime.as_ref().filter(|binding| {
            startup_inspection_generation(binding.provision_generation, generation)
        }) else {
            return Ok(None);
        };
        let request = RuntimeAdoptionRequest::new(
            generation,
            RuntimeHandle::new(binding.runtime_id.clone()),
            crate::sandbox::runtime_mapping::sandbox_spec(sandbox, &self.deployment_id)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        )
        .with_expected_image(&binding.runtime_version);
        let observed = measure(
            Stage::Adoption,
            self.adapter.inspect_runtime(&request),
            |result| match result {
                Ok(None) => layer3_adapter::binding_diagnostics::Outcome::Absent,
                result => layer3_adapter::binding_diagnostics::adapter_outcome(result),
            },
        )
        .await;
        let Some(inspection) = self.binding_result(sandbox, observed).await? else {
            return Ok(None);
        };
        let observed = &inspection.observation;
        self.binding_holds
            .observe_inventory(sandbox, std::slice::from_ref(observed));
        let expected_image =
            URL_SAFE_NO_PAD.encode(Sha256::digest(binding.runtime_version.as_bytes()));
        if !startup_inspection_matches(
            (
                sandbox.id.as_str(),
                request.handle.as_str(),
                generation,
                &expected_image,
            ),
            (
                observed.sandbox_id.as_str(),
                observed.handle.as_str(),
                observed.generation,
                &observed.image_sha256,
            ),
            observed.lifecycle.is_running(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(Some(inspection))
    }

    pub(in crate::sandbox::reconciliation) async fn binding_result<T>(
        &self,
        sandbox: &Sandbox,
        result: layer3_adapter::Result<T>,
    ) -> Result<T, SandboxStoreError> {
        let error = match result {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        if error.is_native_home_identity_refusal() {
            let current = measure(
                Stage::DurableRead,
                self.store.reconciliation_sandbox(&sandbox.id),
                diagnostics::store_outcome,
            )
            .await?;
            match current {
                ReconciliationSandbox::Quarantined => return Err(SandboxStoreError::Conflict),
                ReconciliationSandbox::Present(row)
                    if row.revision > sandbox.revision
                        && (row.runtime != sandbox.runtime
                            || row.lifecycle.suspended_runtime
                                != sandbox.lifecycle.suspended_runtime
                            || row.lifecycle.home != sandbox.lifecycle.home) =>
                {
                    return Err(SandboxStoreError::Conflict);
                }
                _ => {}
            }
            return Err(transient::native_home_identity(error));
        }
        Err(provider_error(error))
    }
}

#[cfg(test)]
#[path = "reconciliation_startup_binding_test_helpers.rs"]
mod test_helpers;
