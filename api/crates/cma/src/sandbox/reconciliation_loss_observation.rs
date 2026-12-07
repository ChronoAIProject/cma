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
        let can_hydrate = sandbox.status == SandboxStatus::Active
            && binding.runtime_id.starts_with("agent-sandbox:")
            && binding.provision_generation == Some(observation.generation)
            && binding.valid_boot_id()
            && sandbox
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|h| h.request.policy.is_native_vct());
        if can_hydrate
            && measure(
                Stage::Adoption,
                crate::sandbox::runtime_attachment::hydrate_bound_runtime(
                    self.adapter.as_ref(),
                    &self.deployment_id,
                    self.store.as_ref(),
                    sandbox,
                    binding,
                    false,
                ),
                adapter_outcome,
            )
            .await
            .is_ok()
        {
            if let Some(published) = self
                .publish_adoption(sandbox, observation, now, true)
                .await?
            {
                return Ok(published);
            }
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
        Ok(self
            .publish_adoption(sandbox, observation, now, false)
            .await?
            .unwrap_or(false))
    }

    async fn publish_adoption(
        &self,
        sandbox: &Sandbox,
        observation: &RuntimeObservation,
        now: SystemTime,
        fallback_on_unavailable: bool,
    ) -> Result<Option<bool>, SandboxStoreError> {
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
                    if fallback_on_unavailable
                        && matches!(
                            status,
                            Err(layer3_adapter::AdapterError::Unavailable(_)
                                | layer3_adapter::AdapterError::AccessRevoked)
                        )
                    {
                        return Ok(None);
                    }
                    let status = self.binding_result(sandbox, status).await?;
                    if !next
                        .runtime_process_matches(&status)
                        .map_err(|error| corrupt(&error.to_string()))?
                        || (matches!(
                            sandbox.status,
                            SandboxStatus::Active | SandboxStatus::Pausing
                        ) && (!status.installation_ready || !status.credential_ready))
                    {
                        return Ok(Some(false));
                    }
                    let expected = next.runtime.clone().expect("adopted runtime is bound");
                    next.record_runtime_boot(&expected, &status, rfc3339_at(now))
                        .map_err(|error| corrupt(&error.to_string()))?;
                    Ok(Some(true))
                },
                |result| match result {
                    Ok(None) => Outcome::Unavailable,
                    Ok(Some(false)) => Outcome::Refused,
                    _ => diagnostics::store_outcome(result),
                },
            )
            .await?;
            match accepted {
                None => return Ok(None),
                Some(false) => return Ok(Some(false)),
                Some(true) => {}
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
        Ok(Some(true))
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
    pub(super) store: Arc<crate::store::MongoSandboxStore>,
    registered_membership: bool,
}

impl BindingPublisher {
    pub(super) fn new(
        store: Arc<crate::store::MongoSandboxStore>,
        registered_membership: bool,
    ) -> Self {
        Self {
            store,
            registered_membership,
        }
    }
}

impl SandboxReconciler {
    pub(super) async fn scoped_binding_page(
        &self,
        view: &ShardView,
        cursor: Option<&layer2_core::agent_ownership::ScopedCursor<String>>,
        shutdown: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<super::startup::StartupPage, SandboxStoreError> {
        use super::{binding_holds::observation::MongoBindingPublisher, startup::StartupPage};

        let scope = view.work_scope().ok_or(SandboxStoreError::Conflict)?;
        let source = self
            .binding_publisher
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let routing = self.routing.as_ref().ok_or(SandboxStoreError::Conflict)?;
        let (client, sandboxes, members) = source.store.reconciliation_collections();
        let publisher = MongoBindingPublisher {
            client,
            sandboxes,
            members: source.registered_membership.then_some(&members),
            ownership: source.store.agent_ownership.as_deref(),
            routing,
            shutdown,
            sandbox_admitted: &source.store.sandbox_admitted,
        };
        let started = *self
            .startup_revision
            .lock()
            .expect("reconciliation startup revision");
        if source.registered_membership && started != Some(scope.placement_revision) {
            let page = self
                .advance_startup_recovery(routing, &publisher, &members, shutdown)
                .await?;
            if matches!(&page, StartupPage::Settled { next: None }) {
                *self
                    .startup_revision
                    .lock()
                    .expect("reconciliation startup revision") = Some(scope.placement_revision);
            }
            Ok(page)
        } else {
            self.recover_binding_page(routing, &scope, cursor, &publisher, shutdown)
                .await
        }
    }
}

#[cfg(test)]
mod retained_fixture_entry {
    use super::*;
    use crate::startup_timing::{observe, Phase};

    const BINDING_CONCURRENCY: usize = 8;

    impl SandboxReconciler {
        pub(crate) async fn run_startup_binding_fixture(&self) -> Result<bool, SandboxStoreError> {
            let view = self
                .current_placement()
                .ok_or(SandboxStoreError::Conflict)?;
            let (_signal, shutdown) = tokio::sync::watch::channel(false);
            Ok(matches!(
                self.scoped_binding_page(&view, None, &shutdown).await?,
                super::super::startup::StartupPage::Settled { next: None }
            ))
        }

        #[cfg(test)]
        pub(crate) async fn initialize(&self, now: SystemTime) -> Result<(), SandboxStoreError> {
            self.initialize_with_exclusion(now, false, &|| false).await
        }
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
            authority: &std::collections::BTreeMap<SandboxId, Sandbox>,
            inventory: &[RuntimeObservation],
            exclusive: bool,
        ) -> (usize, &'static str) {
            if !exclusive {
                return (1, "nonexclusive_context");
            }
            match startup::targets::independent(authority.values(), inventory) {
                Ok(h) => match self.adapter.startup_binding_headroom(&h) {
                    Some(n) if n >= authority.len() => (BINDING_CONCURRENCY, "none"),
                    Some(_) => (1, "capacity_limited"),
                    None => (1, "capacity_unknown"),
                },
                Err(reason) => (1, reason),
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
                target: "cma_startup", parent: None, phase = "binding_reconciliation",
                configured_concurrency = BINDING_CONCURRENCY, effective_concurrency = limit,
                fallback, binding_count = authority.len(), started = report.started,
                settled = report.settled, deferred = report.deferred, active_peak = report.peak,
                outcome, "API startup binding batch settled"
            );
            phase.finish(outcome, Some(report.settled));
            if let Some(error) = report.error {
                return Err(error);
            }
            if stopping() {
                return Ok(());
            }
            if report.deferred > 0 {
                // Startup cleanup does not consult binding holds; defer to background sweep.
                tracing::warn!(target: "cma_startup", parent: None, deferred_bindings = report.deferred,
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
            let custody = binding_holds::BindingResources::from_global_authority(
                authority.values(),
                &inventory,
            );
            observe(
                "home_reconciliation",
                self.finish_fixture_home_inventory(custody, stopping),
                |counts| Some(counts.0 + counts.1),
            )
            .await
            .map(|_| ())
        }

        async fn finish_fixture_home_inventory(
            &self,
            custody: binding_holds::BindingResources,
            stopping: &impl Fn() -> bool,
        ) -> Result<(usize, usize), SandboxStoreError> {
            use crate::sandbox::reconciliation::homes::{
                HomeInventory, HomeInventoryStep, OrphanLease,
            };
            let mut inventory = HomeInventory::new(
                OrphanLease {
                    member_instance_id: "fixture-member".into(),
                    placement_revision: 0,
                    fence: 0,
                },
                custody,
            );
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
