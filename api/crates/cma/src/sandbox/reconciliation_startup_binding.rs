//! Retryable startup failures defer one binding while its authority stays fenced.
use super::super::binding_holds::BindingAttempt;
#[cfg(test)]
use super::super::corrupt;
use super::super::{diagnostics, provider_error, transient, SandboxReconciler};
use super::{bound_store_step, BindingObservation, Publication, ScopedBindingStore, STORE_STEP};
#[cfg(test)]
use crate::sandbox::reconciliation::binding_holds::observation::MongoBindingPublisher;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::ReconciliationSandbox;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use layer3_adapter::binding_diagnostics::{measure, Stage};
#[cfg(test)]
use layer3_adapter::RuntimeObservation;
use layer3_adapter::{RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime};

#[cfg(test)]
const ATTEMPTS: usize = 3;
const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) enum BindingStep {
    Settled,
    AuthorityLost,
    RevisionConflict { from_publication: bool },
}

fn settle_hold(hold: &mut Option<BindingAttempt<'_>>) -> BindingStep {
    if let Some(hold) = hold.take() {
        hold.complete();
    }
    BindingStep::Settled
}

fn settle_if(ok: bool, hold: &mut Option<BindingAttempt<'_>>) -> BindingStep {
    if ok {
        settle_hold(hold)
    } else {
        BindingStep::AuthorityLost
    }
}

fn conflict_step(current: &(impl Fn() -> bool + Sync), from_publication: bool) -> BindingStep {
    if current() {
        BindingStep::RevisionConflict { from_publication }
    } else {
        BindingStep::AuthorityLost
    }
}

impl SandboxReconciler {
    pub(crate) fn with_startup_native_home_hold(mut self, enabled: bool) -> Self {
        self.startup_native_home_hold_enabled = enabled;
        self
    }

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
        if sandbox.status == SandboxStatus::Reviving && sandbox.runtime.is_none() {
            let ok = self
                .reconcile_dispatched_revive(scope, sandbox, current)
                .await?;
            return Ok(settle_if(ok, hold));
        }
        if sandbox.status == SandboxStatus::Paused {
            bound_store_step(
                STORE_STEP,
                "startup lost Revive admission",
                self.store.recover_lost_revive(sandbox, scope),
            )
            .await?;
            return Ok(settle_if(current(), hold));
        }
        if matches!(
            sandbox.status,
            SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
        ) || sandbox.runtime.is_none()
        {
            return Ok(settle_hold(hold));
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
        let inspection = match inspection {
            Ok(Some(inspection)) => inspection,
            Err(SandboxStoreError::Unavailable(_))
                if failure == Some(transient::StartupFailure::Unavailable) =>
            {
                hold.take().unwrap().unavailable();
                return Err(SandboxStoreError::Unavailable(
                    "startup binding observation is unavailable".into(),
                ));
            }
            Err(SandboxStoreError::Conflict) | Ok(None) => {
                hold.take().unwrap().raced();
                return Ok(BindingStep::Settled);
            }
            Err(SandboxStoreError::Unavailable(_)) if failure.is_some() => {
                hold.take().unwrap().refused();
                return Ok(BindingStep::Settled);
            }
            Err(error) => return Err(error),
        };
        let Some(status) = inspection.status.as_ref() else {
            hold.take().unwrap().refused();
            return Ok(BindingStep::Settled);
        };
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        let publication = match publisher
            .publish_binding(
                scope,
                BindingObservation {
                    sandbox,
                    lease: lease.as_ref(),
                    generation,
                    status,
                    observed_at,
                },
            )
            .await
        {
            Ok(publication) => publication,
            Err(SandboxStoreError::Conflict) => return Ok(conflict_step(current, true)),
            Err(error) => return Err(error),
        };
        if !current() {
            return Ok(BindingStep::AuthorityLost);
        }
        match publication {
            Publication::Published => {
                publisher.wake_sandbox(&sandbox.id);
                Ok(settle_hold(hold))
            }
            Publication::AlreadyObserved => Ok(settle_hold(hold)),
            Publication::StaleFence | Publication::Superseded => Ok(conflict_step(current, true)),
        }
    }

    /// Inspect the exact retained binding. Placement and a provider observation
    /// are independent evidence. Publication must recheck both.
    pub(in crate::sandbox::reconciliation) async fn inspect_retained_binding(
        &self,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<Option<RuntimeInspection>, SandboxStoreError> {
        let Some(binding) = sandbox
            .runtime
            .as_ref()
            .filter(|binding| generation != 0 && binding.provision_generation == Some(generation))
        else {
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
        if observed.sandbox_id != sandbox.id.as_str()
            || observed.handle != request.handle
            || observed.generation != generation
            || observed.image_sha256 != expected_image
            || !observed.lifecycle.is_running()
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(Some(inspection))
    }

    #[cfg(test)]
    pub(in crate::sandbox::reconciliation) async fn reconcile_startup_binding(
        &self,
        sandbox: &Sandbox,
        inventory: &[RuntimeObservation],
        floor: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let Some(hold) = self.binding_holds.begin(sandbox, inventory) else {
            return Ok(false);
        };
        for attempt in 1..=ATTEMPTS {
            let (result, failure) = transient::classify(async {
                let fresh;
                let (current, now) = if attempt == 1 {
                    // Inventory and authority reads may outlive the startup
                    // timestamp while another writer advances this parent.
                    (sandbox, SystemTime::now().max(floor))
                } else {
                    let ReconciliationSandbox::Present(current) =
                        self.store.reconciliation_sandbox(&sandbox.id).await?
                    else {
                        return Ok(true);
                    };
                    hold.observe(&current, inventory);
                    current
                        .validate()
                        .map_err(|error| corrupt(&error.to_string()))?;
                    // Parallel admission proved disjoint targets only for the
                    // original snapshot. Keep changed aliases protected for
                    // the background sweep, after this batch has drained.
                    if current.runtime != sandbox.runtime
                        || current.lifecycle.suspended_runtime
                            != sandbox.lifecycle.suspended_runtime
                        || current.lifecycle.home != sandbox.lifecycle.home
                    {
                        return Ok(false);
                    }
                    fresh = *current;
                    // A concurrent writer may have advanced updated_at since
                    // startup began. Keep an explicit future floor intact; do
                    // not move any provider-observation boundary forward.
                    (&fresh, SystemTime::now().max(floor))
                };
                self.reconcile_binding(current, inventory, now, true).await
            })
            .await;
            match result {
                Ok(true) => {
                    hold.complete();
                    return Ok(true);
                }
                Ok(false) => break,
                Err(SandboxStoreError::Conflict) => {
                    tracing::warn!(target: "cma_startup", parent: None,
                        attempt, attempt_limit = ATTEMPTS,
                        retry = attempt < ATTEMPTS,
                        "Sandbox revision conflict during startup binding reconciliation");
                }
                Err(SandboxStoreError::Unavailable(_))
                    if failure == Some(transient::StartupFailure::Unavailable) =>
                {
                    // One unreachable runtime must not stop the process. The
                    // hold keeps its runtime, Claim and home protected, and a
                    // deferred binding already skips every startup cleanup.
                    // Hashed like other lifecycle diagnostics, so an operator can
                    // find a wedged runtime without logging its identifier.
                    let sandbox_hash =
                        format!("{:x}", Sha256::digest(sandbox.id.as_str().as_bytes()));
                    tracing::warn!(target: "cma_startup", parent: None, attempt, sandbox_hash,
                        "Sandbox runtime unavailable during startup binding; deferred to background reconciliation");
                    hold.unavailable();
                    return Ok(false);
                }
                Err(SandboxStoreError::Unavailable(_))
                    if matches!(
                        failure,
                        Some(
                            transient::StartupFailure::NativePoolConfigurationDrift
                                | transient::StartupFailure::AdmittedSandboxSpecDrift
                        )
                    ) || (failure
                        == Some(transient::StartupFailure::NativePoolDefinitionAbsent)
                        && sandbox.runtime.is_some()
                        && sandbox
                            .lifecycle
                            .home
                            .as_ref()
                            .is_some_and(|home| home.retained_native_claim().is_some()))
                        || (self.startup_native_home_hold_enabled
                            && failure == Some(transient::StartupFailure::NativeHomeIdentity)) =>
                {
                    let sandbox_hash =
                        format!("{:x}", Sha256::digest(sandbox.id.as_str().as_bytes()));
                    let reason = match failure {
                        Some(transient::StartupFailure::NativePoolConfigurationDrift) => {
                            "native_pool_configuration_drift"
                        }
                        Some(transient::StartupFailure::AdmittedSandboxSpecDrift) => {
                            "admitted_sandbox_spec_drift"
                        }
                        Some(transient::StartupFailure::NativePoolDefinitionAbsent) => {
                            "native_pool_definition_absent"
                        }
                        _ => "native_home_identity_refused",
                    };
                    tracing::warn!(target: "cma_startup", parent: None, attempt, sandbox_hash, reason,
                        "Sandbox native binding deferred to background reconciliation");
                    hold.refused();
                    return Ok(false);
                }
                Err(error) => {
                    if matches!(error, SandboxStoreError::Corrupt(_))
                        && matches!(
                            self.store.reconciliation_sandbox(&sandbox.id).await?,
                            ReconciliationSandbox::Quarantined
                        )
                    {
                        hold.complete();
                        return Ok(true);
                    }
                    return Err(error);
                }
            }
        }
        hold.raced();
        Ok(false)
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
impl BindingObservation<'_> {
    pub(in crate::sandbox::reconciliation) async fn exercise_fixture_bindings(
        &self,
        publisher: &MongoBindingPublisher<'_>,
        scope: &WorkScope<'_>,
        readback: bool,
    ) {
        use mongodb::bson::{doc, Bson};

        let sandboxes = publisher.sandboxes;
        let filter = doc! { "_id": self.sandbox.id.as_str() };
        let row = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
        let record = row.get_document("record").unwrap();
        let runtime = record.get_document("runtime").unwrap();
        let home = record
            .get_document("lifecycle")
            .unwrap()
            .get_document("home")
            .unwrap();
        let mut new_runtime = runtime.clone();
        new_runtime.insert("runtime_id", "fixture-replacement");
        let mut new_home = home.clone();
        new_home.insert("released", true);
        let variants = [
            ("record.runtime", None, runtime, false),
            ("record.runtime", Some(Bson::Null), runtime, false),
            (
                "record.runtime",
                Some(Bson::String("malformed".into())),
                runtime,
                true,
            ),
            (
                "record.runtime",
                Some(Bson::Document(new_runtime)),
                runtime,
                false,
            ),
            (
                "record.lifecycle.home",
                Some(Bson::Document(new_home)),
                home,
                false,
            ),
        ];
        for (field, value, original, malformed) in variants {
            let update = match value {
                Some(value) => doc! { "$set": { (field): value } },
                None => doc! { "$unset": { (field): "" } },
            };
            sandboxes.update_one(filter.clone(), update).await.unwrap();
            let result = if readback {
                self.resolve_commit(
                    sandboxes,
                    std::time::Duration::from_millis(10),
                    std::future::pending(),
                )
                .await
            } else {
                publisher.publish_binding(scope, *self).await
            };
            sandboxes
                .update_one(filter.clone(), doc! { "$set": { (field): original } })
                .await
                .unwrap();
            if malformed {
                assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
            } else if readback {
                assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
            } else {
                assert_eq!(result.unwrap(), Publication::Superseded);
            }
            assert!(
                futures_util::FutureExt::now_or_never(publisher.sandbox_admitted.notified())
                    .is_none()
            );
        }
        let mut historical = home.clone();
        let request = historical.remove("request").unwrap();
        historical.insert("request", request);
        if readback || publisher.members.is_none() {
            historical.remove("released");
        }
        sandboxes
            .update_one(
                filter,
                doc! { "$set": { "record.lifecycle.home": historical } },
            )
            .await
            .unwrap();
    }
}
