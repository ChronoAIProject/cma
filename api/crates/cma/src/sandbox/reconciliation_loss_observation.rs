//! One identity-bearing outcome even when the binding deadline drops recovery.
use super::*;

pub(super) struct LossObservation<'a> {
    sandbox: &'a SandboxId,
    started: std::time::Instant,
    outcome: &'static str,
}
impl<'a> LossObservation<'a> {
    pub(super) fn new(sandbox: &'a SandboxId) -> Self {
        Self {
            sandbox,
            started: std::time::Instant::now(),
            outcome: "cancelled",
        }
    }
    pub(super) fn finish(&mut self, result: &Result<SandboxRuntimeLossOutcome, SandboxStoreError>) {
        self.outcome = match result {
            Ok(SandboxRuntimeLossOutcome::RecoveryScheduled) => "recovery_scheduled",
            Ok(SandboxRuntimeLossOutcome::Failed) => "failed",
            Ok(SandboxRuntimeLossOutcome::Superseded) => "superseded",
            Ok(SandboxRuntimeLossOutcome::NotEligible) => "not_eligible",
            Err(_) => "error",
        };
    }
}
impl Drop for LossObservation<'_> {
    fn drop(&mut self) {
        tracing::info!(sandbox_id = %self.sandbox, outcome = self.outcome,
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            "runtime loss reconciliation outcome");
    }
}

impl SandboxReconciler {
    pub(super) async fn adopt(
        &self,
        sandbox: &Sandbox,
        observation: &RuntimeObservation,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        if observation.sandbox_id != sandbox.id.as_str() {
            return Err(corrupt(
                "bound provider runtime belongs to a different Sandbox",
            ));
        }
        if !observation.lifecycle.is_running() {
            return Ok(false);
        }
        let binding = sandbox
            .runtime
            .as_ref()
            .expect("only bound runtimes are adopted");
        if binding
            .provision_generation
            .is_some_and(|expected| expected != observation.generation)
        {
            return Err(corrupt(
                "bound provider runtime generation disagrees with durable authority",
            ));
        }
        let request = RuntimeAdoptionRequest::new(
            observation.generation,
            observation.handle.clone(),
            sandbox_spec(sandbox, &self.deployment_id)
                .map_err(|error| corrupt(&error.to_string()))?,
        )
        .with_expected_image(&binding.runtime_version);
        let adopted = measure(
            Stage::Adoption,
            self.adapter.adopt_runtime(&request),
            |result| match result {
                Ok(None) => Outcome::Absent,
                _ => adapter_outcome(result),
            },
        )
        .await;
        let Some(adopted) = self.binding_result(sandbox, adopted).await? else {
            return Ok(false);
        };
        if adopted != *observation {
            return Ok(false);
        }
        self.publish_adoption(sandbox, observation, now).await
    }

    async fn publish_adoption(
        &self,
        sandbox: &Sandbox,
        observation: &RuntimeObservation,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let binding = sandbox
            .runtime
            .as_ref()
            .expect("only bound runtimes are adopted");
        let mut next = sandbox.clone();
        if binding.provision_generation.is_none() {
            next.record_adopted_runtime_generation(
                binding,
                observation.generation,
                rfc3339_at(now),
            )
            .map_err(|error| corrupt(&error.to_string()))?;
        }
        if sandbox.lifecycle.home.is_some() {
            let accepted = measure(
                Stage::Status,
                async {
                    self.check_current_sandbox(&sandbox.id)?;
                    let status = self.adapter.runtime_status(&observation.handle).await;
                    let status = self.binding_result(sandbox, status).await?;
                    if !next
                        .runtime_process_matches(&status)
                        .map_err(|error| corrupt(&error.to_string()))?
                        || (matches!(
                            sandbox.status,
                            SandboxStatus::Active | SandboxStatus::Pausing
                        ) && (!status.installation_ready || !status.credential_ready))
                    {
                        return Ok(false);
                    }
                    let expected = next.runtime.clone().expect("adopted runtime is bound");
                    next.record_runtime_boot(&expected, &status, rfc3339_at(now))
                        .map_err(|error| corrupt(&error.to_string()))?;
                    Ok(true)
                },
                |result| match result {
                    Ok(false) => Outcome::Refused,
                    _ => diagnostics::store_outcome(result),
                },
            )
            .await?;
            if !accepted {
                return Ok(false);
            }
        }

        self.check_current_sandbox(&sandbox.id)?;
        if next != *sandbox {
            measure(
                Stage::Transaction,
                self.store.save_sandbox(sandbox.revision, next),
                diagnostics::store_outcome,
            )
            .await?;
        } else {
            // An already recorded boot needs no write CAS. Still fence the
            // current attempt before releasing its hold: status may have
            // completed after another durable writer changed the parent.
            measure(
                Stage::DurableRead,
                async {
                    if !matches!(self.store.reconciliation_sandbox(&sandbox.id).await?,
                        ReconciliationSandbox::Present(current) if current.as_ref() == sandbox)
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    Ok(())
                },
                diagnostics::store_outcome,
            )
            .await?;
        }
        Ok(true)
    }

    pub(crate) fn with_runtime_loss_bounded_proof(mut self, enabled: bool) -> Self {
        self.runtime_loss_bounded_proof_enabled = enabled;
        self
    }
    pub(super) async fn recover_missing(
        &self,
        sandbox: &Sandbox,
        observed_at: SystemTime,
        startup: bool,
    ) -> Result<bool, SandboxStoreError> {
        let mut observation = loss_observation::LossObservation::new(&sandbox.id);
        // The caller captured this boundary before its final absence proof.
        // Never advance it after provider I/O: doing so would let an older
        // Pending/absent observation authorize recovery over newer Agent work.
        let interruption_cause =
            interruption::observe(self.adapter.as_ref(), sandbox, observed_at).await;
        self.check_current_sandbox(&sandbox.id)?;
        let request = SandboxRuntimeLossRequest {
            sandbox_id: sandbox.id.clone(),
            expected_revision: sandbox.revision,
            expected_runtime: sandbox.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: sandbox.lifecycle.home.is_some()
                && sandbox
                    .runtime
                    .as_ref()
                    .is_some_and(|binding| binding.runtime_id.starts_with("agent-sandbox:")),
            interruption_cause,
            observed_at: rfc3339_at(observed_at),
        };
        let outcome = measure(
            Stage::Transaction,
            async {
                if startup {
                    self.store.recover_startup_runtime_loss(request).await
                } else {
                    self.store.recover_runtime_loss(request).await
                }
            },
            diagnostics::loss_outcome,
        )
        .await;
        observation.finish(&outcome);
        let outcome = outcome?;
        Ok(matches!(
            outcome,
            SandboxRuntimeLossOutcome::RecoveryScheduled | SandboxRuntimeLossOutcome::Failed
        ))
    }
}

pub(super) struct BindingPublisher {
    store: Arc<crate::store::MongoSandboxStore>,
    routing: DispatchRouting,
    registered_membership: bool,
}

impl BindingPublisher {
    pub(super) fn new(
        store: Arc<crate::store::MongoSandboxStore>,
        routing: DispatchRouting,
        registered_membership: bool,
    ) -> Self {
        Self {
            store,
            routing,
            registered_membership,
        }
    }

    pub(super) fn checkpoint_members(
        &self,
    ) -> Option<mongodb::Collection<mongodb::bson::Document>> {
        self.registered_membership
            .then(|| self.store.reconciliation_members())
    }

    fn is_current(&self, scope: &layer2_core::agent_ownership::WorkScope<'_>) -> bool {
        self.routing
            .snapshot(tokio::time::Instant::now())
            .is_some_and(|view| {
                view.work_scope().is_some_and(|current| {
                    current.placement_revision == scope.placement_revision
                        && current.member_instance_id == scope.member_instance_id
                        && current.protocol == scope.protocol
                        && current.buckets == scope.buckets
                })
            })
    }
}

#[async_trait::async_trait]
impl super::startup::ScopedBindingStore for BindingPublisher {
    async fn observed_lease(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<layer2_core::sandbox::lifecycle::ActiveOpLease>, SandboxStoreError> {
        if !self.is_current(scope) {
            return Err(SandboxStoreError::Conflict);
        }
        self.store.observed_binding_lease(scope, sandbox).await
    }

    async fn publish_binding(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        observation: super::binding_holds::observation::BindingObservation<'_>,
    ) -> Result<super::binding_holds::observation::Publication, SandboxStoreError> {
        use super::binding_holds::observation::Publication;
        if !self.is_current(scope) {
            return Ok(Publication::Superseded);
        }
        let (mut session, sandboxes) = self
            .store
            .reconciliation_binding_session(
                scope,
                &observation.sandbox.id,
                self.registered_membership,
            )
            .await?;
        let result = if self.is_current(scope) {
            observation.publish_in(sandboxes, &mut session).await
        } else {
            Ok(Publication::Superseded)
        };
        if matches!(&result, Ok(Publication::Published)) && self.is_current(scope) {
            self.store
                .commit_reconciliation_binding(&mut session)
                .await?;
            Ok(Publication::Published)
        } else {
            self.store
                .abort_reconciliation_binding(&mut session)
                .await?;
            match result {
                Ok(Publication::Published) => Ok(Publication::Superseded),
                result => result,
            }
        }
    }

    fn wake_sandbox(&self, _: &SandboxId) {
        self.store.sandbox_admitted.notify_one();
    }
}

#[cfg(test)]
mod retained_fixture_entry {
    use super::*;
    use crate::startup_timing::{observe, Phase};

    const BINDING_CONCURRENCY: usize = 8;

    impl SandboxReconciler {
        /// General/reused callers without exclusive ownership keep the old serial path.
        #[cfg(test)]
        pub(crate) async fn initialize(&self, now: SystemTime) -> Result<(), SandboxStoreError> {
            self.initialize_with_exclusion(now, false, &|| false).await
        }

        /// Whether a binding hold currently protects this Sandbox.
        #[cfg(test)]
        pub(crate) fn binding_held(&self, id: &str) -> bool {
            self.binding_holds.contains(id)
        }

        #[cfg(test)]
        pub(crate) async fn initialize_before_workers(
            &self,
            now: SystemTime,
        ) -> Result<(), SandboxStoreError> {
            self.initialize_with_exclusion(now, true, &|| false).await
        }

        pub(crate) fn startup_binding_schedule(
            &self,
            authority: &std::collections::BTreeMap<
                layer2_core::SandboxId,
                layer2_core::sandbox::Sandbox,
            >,
            inventory: &[layer3_adapter::RuntimeObservation],
            exclusive: bool,
        ) -> (usize, &'static str) {
            if exclusive {
                match startup::targets::independent(authority.values(), inventory) {
                    Ok(handles) => match self.adapter.startup_binding_headroom(&handles) {
                        Some(headroom) if headroom >= authority.len() => {
                            (BINDING_CONCURRENCY, "none")
                        }
                        Some(_) => (1, "capacity_limited"),
                        None => (1, "capacity_unknown"),
                    },
                    Err(reason) => (1, reason),
                }
            } else {
                (1, "nonexclusive_context")
            }
        }

        async fn initialize_with_exclusion(
            &self,
            now: SystemTime,
            exclusive: bool,
            stopping: &impl Fn() -> bool,
        ) -> Result<(), SandboxStoreError> {
            if stopping() {
                return Ok(());
            }
            let inventory = observe(
                "runtime_inventory",
                self.adapter.runtime_inventory(),
                |rows| Some(rows.len()),
            )
            .await
            .map_err(provider_error)?;
            if stopping() {
                return Ok(());
            }
            let authority = observe("durable_authority", self.authority(), |rows| {
                Some(rows.len())
            })
            .await?;
            let (limit, fallback) =
                self.startup_binding_schedule(&authority, &inventory, exclusive);
            let phase = Phase::new("binding_reconciliation");
            let report = startup::batch::run(authority.values(), limit, stopping, |sandbox| {
                self.reconcile_startup_binding(sandbox, &inventory, now)
            })
            .await;
            let outcome = if report.error.is_some() {
                "error"
            } else {
                "ok"
            };
            tracing::info!(
                target: "cma_startup",
                parent: None,
                phase = "binding_reconciliation",
                configured_concurrency = BINDING_CONCURRENCY,
                effective_concurrency = limit,
                fallback,
                binding_count = authority.len(),
                started = report.started,
                settled = report.settled,
                deferred = report.deferred,
                active_peak = report.peak,
                outcome,
                "API startup binding batch settled"
            );
            phase.finish(outcome, Some(report.settled));
            if let Some(error) = report.error {
                return Err(error);
            }
            if stopping() {
                return Ok(());
            }
            if report.deferred > 0 {
                // Startup cleanup does not consult binding holds. Leave every
                // cleanup phase to the fresh, hold-aware background sweep when
                // even one binding remains unresolved; a conflict grants no
                // authority to reclaim its runtime, native Claim or home.
                tracing::warn!(target: "cma_startup", parent: None,
                    deferred_bindings = report.deferred,
                    "API startup cleanup deferred until held bindings reconcile");
                return Ok(());
            }
            observe(
                "orphan_reconciliation",
                async {
                    for observation in &inventory {
                        if stopping() {
                            break;
                        }
                        self.reconcile_runtime(observation).await?;
                    }
                    Ok::<_, SandboxStoreError>(())
                },
                |_| Some(inventory.len()),
            )
            .await?;
            if stopping() {
                return Ok(());
            }
            observe(
                "home_reconciliation",
                self.finish_fixture_home_inventory(stopping),
                |counts| Some(counts.0 + counts.1),
            )
            .await
            .map(|_| ())
        }

        async fn finish_fixture_home_inventory(
            &self,
            stopping: &impl Fn() -> bool,
        ) -> Result<(usize, usize), SandboxStoreError> {
            use crate::sandbox::reconciliation::homes::{
                HomeInventory, HomeInventoryStep, OrphanLease,
            };
            let mut inventory = HomeInventory::new(OrphanLease {
                member_instance_id: "fixture-member".into(),
                placement_revision: 0,
                fence: 0,
            });
            while !stopping() {
                match inventory.advance(self, self).await? {
                    HomeInventoryStep::Yielded => {}
                    HomeInventoryStep::Complete => return Ok((0, 0)),
                    HomeInventoryStep::AuthorityLost => return Err(SandboxStoreError::Conflict),
                }
            }
            Ok((0, 0))
        }
    }
}
