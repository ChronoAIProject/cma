//! Page acceptance is atomic; an incomplete scan never grants cleanup authority.
use super::corrupt;
use layer2_core::{
    sandbox::{
        store::{Page, PageRequest},
        Sandbox, SandboxStoreError,
    },
    SandboxId,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Authority {
    pub(super) request: PageRequest,
    pub(super) items: BTreeMap<SandboxId, Sandbox>,
}

impl Authority {
    pub(super) fn accept(&mut self, page: Page<Sandbox>) -> Result<bool, SandboxStoreError> {
        let mut previous = self.request.cursor.as_deref();
        for sandbox in &page.items {
            sandbox
                .validate()
                .map_err(|error| corrupt(&error.to_string()))?;
            if previous.is_some_and(|id| id >= sandbox.id.as_str())
                || self.items.contains_key(&sandbox.id)
            {
                return Err(corrupt("runtime authority scan is not strictly ordered"));
            }
            previous = Some(sandbox.id.as_str());
        }
        if page.items.len() > usize::from(self.request.limit)
            || page
                .next
                .as_ref()
                .is_some_and(|next| page.items.is_empty() || previous != Some(next.as_str()))
        {
            return Err(corrupt("runtime authority scan did not advance completely"));
        }
        self.items.extend(
            page.items
                .into_iter()
                .map(|sandbox| (sandbox.id.clone(), sandbox)),
        );
        self.request.cursor = page.next;
        Ok(self.request.cursor.is_none())
    }
}

#[cfg(test)]
mod startup_fixture {
    // These fixtures exercise the historical overlap and provider-failure cases
    // directly. Startup itself runs through lifecycle worker supervision.
    use super::super::startup::{batch, targets};
    use super::super::{provider_error, SandboxReconciler};
    use crate::startup_timing::{observe, Phase};
    use layer2_core::sandbox::SandboxStoreError;
    use std::time::SystemTime;

    const BINDING_CONCURRENCY: usize = 8;

    impl SandboxReconciler {
        /// General/reused callers without exclusive ownership keep the old serial path.
        pub(crate) async fn initialize(&self, now: SystemTime) -> Result<(), SandboxStoreError> {
            self.initialize_with_exclusion(now, false, &|| false).await
        }

        /// Whether a binding hold currently protects this Sandbox.
        pub(crate) fn binding_held(&self, id: &str) -> bool {
            self.binding_holds.contains(id)
        }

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
                match targets::independent(authority.values(), inventory) {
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
            let report = batch::run(authority.values(), limit, stopping, |sandbox| {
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
                self.finish_fixture_homes(stopping),
                |counts| Some(counts.0 + counts.1),
            )
            .await
            .map(|_| ())
        }
        async fn finish_fixture_homes(
            &self,
            stopping: &impl Fn() -> bool,
        ) -> Result<(usize, usize), SandboxStoreError> {
            let claims = self.reconcile_native_claims(stopping).await?;
            if stopping() {
                return Ok((claims, 0));
            }
            let Some(homes) = self.adapter.home_volumes() else {
                return Ok((claims, 0));
            };
            let inventory = homes.inventory().await.map_err(provider_error)?;
            let count = inventory.len();
            for observed in inventory {
                if stopping() {
                    break;
                }
                self.reconcile_home(&observed).await?;
            }
            tracing::info!(target: "cma_startup", parent: None,
                native_claim_count = claims, home_count = count,
                "API startup home reconciliation counts");
            Ok((claims, count))
        }

        async fn reconcile_native_claims(
            &self,
            stopping: &impl Fn() -> bool,
        ) -> Result<usize, SandboxStoreError> {
            let Some(pools) = self.adapter.native_pools() else {
                return Ok(0);
            };
            let inventory = pools.inventory_claims().await.map_err(provider_error)?;
            let count = inventory.len();
            for claim in inventory {
                if stopping() {
                    break;
                }
                self.reconcile_native_claim(&claim).await?;
            }
            Ok(count)
        }
    }
}
