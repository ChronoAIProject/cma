//! Discover unused definitions and retire them under explicit mutation authority.
use std::{collections::BTreeMap, sync::Arc, time::Duration};

use layer2_core::StoreError;
use layer3_adapter::{
    agent_sandbox::{
        ColdPoolMutation, ColdPoolMutationGuard, ColdPoolOperation, ColdPoolResponse,
        NativePoolBinding, NativePoolControl, NativePoolRetirement,
    },
    AdapterError, HomeVolumeScope, ReleasedRuntime, SandboxAdapter,
};
use tokio::{sync::watch, task::JoinHandle, time::MissedTickBehavior};

use super::{NativeWarmPools, RELEASE_SETTLE};
use crate::{
    config::runtime_canary::Catalog,
    store::native_cold_pool_retirements::{
        same_image, Hold, MongoColdPoolRetirements, MutationMode, Phase, ReleaseUnsettled,
        SweepLease,
    },
};

const INTERVAL: Duration = Duration::from_secs(300);
const SWEEP_BUDGET: Duration = Duration::from_secs(65);
const DISCOVERY_BATCH: usize = 8;
const RETIREMENT_BATCH: i64 = 2;

pub(super) struct Worker {
    store: MongoColdPoolRetirements,
    canaries: Catalog,
    mutation_scope: Option<HomeVolumeScope>,
    fixed_release: Option<ReleasedRuntime>,
}

struct MutationGuard<'a> {
    worker: &'a Worker,
    lease: &'a SweepLease,
}

fn mutation_unavailable(_: StoreError) -> AdapterError {
    AdapterError::Unavailable("cold pool mutation authority is unavailable".into())
}

#[async_trait::async_trait]
impl ColdPoolMutationGuard for MutationGuard<'_> {
    async fn allows(&self, binding: &NativePoolBinding) -> layer3_adapter::Result<bool> {
        if !self
            .worker
            .store
            .current(self.lease)
            .await
            .map_err(mutation_unavailable)?
        {
            return Ok(false);
        }
        Ok(self
            .worker
            .mutation_mode()
            .await
            .map_err(mutation_unavailable)?
            .allows(binding))
    }

    async fn admit_dispatch(
        &self,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
        namespace: &str,
        resource_version: &str,
    ) -> layer3_adapter::Result<Option<String>> {
        let Some(scope) = &self.worker.mutation_scope else {
            return Ok(None);
        };
        self.worker
            .store
            .admit_dispatch(
                scope,
                self.lease,
                binding,
                operation,
                namespace,
                resource_version,
            )
            .await
            .map_err(mutation_unavailable)
    }

    async fn observe(
        &self,
        binding: &NativePoolBinding,
        request: &ColdPoolMutation,
        response: ColdPoolResponse,
    ) -> layer3_adapter::Result<bool> {
        let Some(scope) = &self.worker.mutation_scope else {
            return Ok(false);
        };
        self.worker
            .store
            .observe_mutation(scope, binding, request, response)
            .await
            .map_err(mutation_unavailable)
    }

    async fn marker_confirmed(&self, binding: &NativePoolBinding) -> layer3_adapter::Result<bool> {
        let Some(scope) = &self.worker.mutation_scope else {
            return Ok(false);
        };
        self.worker
            .store
            .marker_confirmed(scope, binding)
            .await
            .map_err(mutation_unavailable)
    }

    async fn confirm_absence(
        &self,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
    ) -> layer3_adapter::Result<bool> {
        let Some(scope) = &self.worker.mutation_scope else {
            return Ok(false);
        };
        self.worker
            .store
            .confirm_absence(scope, binding, operation)
            .await
            .map_err(mutation_unavailable)
    }
}

#[derive(Debug, thiserror::Error)]
enum SweepError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("cold pool provider evidence is unavailable")]
    Provider(#[from] AdapterError),
}

#[derive(Debug, PartialEq, Eq)]
enum Disposition {
    Eligible,
    Held(String),
    ReleaseUnsettled(ReleaseUnsettled),
}

impl From<Hold> for Disposition {
    fn from(hold: Hold) -> Self {
        match hold {
            Hold::ReleaseUnsettled(lanes) => Self::ReleaseUnsettled(lanes),
            other => Self::Held(format!("{other:?}")),
        }
    }
}

impl NativeWarmPools {
    pub(crate) fn with_cold_pool_discovery(
        mut self: Arc<Self>,
        store: MongoColdPoolRetirements,
        canaries: Catalog,
        mutation_scope: Option<HomeVolumeScope>,
        fixed_release: Option<ReleasedRuntime>,
    ) -> Arc<Self> {
        Arc::make_mut(&mut self).cold_retirements = Some(Arc::new(Worker {
            store,
            canaries,
            mutation_scope,
            fixed_release,
        }));
        self
    }

    pub(crate) fn has_cold_pool_discovery(&self) -> bool {
        self.cold_retirements.is_some()
    }

    pub(crate) fn spawn_cold_pool_discovery(
        &self,
        member_instance_id: String,
        shutdown: watch::Receiver<bool>,
    ) -> Option<JoinHandle<()>> {
        self.cold_retirements.as_ref().map(|worker| {
            worker
                .clone()
                .spawn(self.adapter.clone(), member_instance_id, shutdown)
        })
    }
}

impl Worker {
    async fn mutation_mode(&self) -> Result<MutationMode, StoreError> {
        self.store.mutation_mode(self.mutation_scope.as_ref()).await
    }

    fn spawn(
        self: Arc<Self>,
        adapter: Arc<dyn SandboxAdapter>,
        member_instance_id: String,
        mut shutdown: watch::Receiver<bool>,
    ) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(INTERVAL);
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = shutdown.changed() => break,
                    _ = interval.tick() => {
                        let outcome = tokio::time::timeout(
                            SWEEP_BUDGET,
                            self.sweep(adapter.as_ref(), &member_instance_id),
                        ).await;
                        match outcome {
                            Ok(Ok(())) => (),
                            Ok(Err(error)) => tracing::warn!(%error, "native cold pool sweep held"),
                            Err(_) => tracing::warn!("native cold pool sweep exhausted its time budget"),
                        }
                    }
                }
            }
        })
    }

    async fn sweep(
        &self,
        adapter: &dyn SandboxAdapter,
        member_instance_id: &str,
    ) -> Result<(), SweepError> {
        let Some(provider) = adapter.native_pools() else {
            return Ok(());
        };
        let Some(lease) = self.store.claim_sweep_for(member_instance_id).await? else {
            return Ok(());
        };

        let mode = self.mutation_mode().await?;
        let mut started = 0;
        for binding in self.store.due(&lease, RETIREMENT_BATCH, &mode).await? {
            self.retire(provider, &lease, &binding).await?;
            started += 1;
        }
        let mut inventory = provider.inventory().await?;
        inventory.sort_unstable_by(|left, right| left.binding.name.cmp(&right.binding.name));
        let candidates = inventory
            .into_iter()
            .filter(|row| row.desired_replicas == 0)
            .map(|row| row.binding)
            .filter(|binding| {
                lease
                    .after_pool
                    .as_ref()
                    .is_none_or(|name| binding.name > *name)
            })
            .take(DISCOVERY_BATCH)
            .collect::<Vec<_>>();
        let provider_holds = provider
            .cold_pool_discovery(&candidates, created_before(&lease))
            .await?;
        if provider_holds.len() != candidates.len() {
            return Err(AdapterError::Rejected("incomplete cold pool discovery".into()).into());
        }
        let mut counts = BTreeMap::new();
        let mut provider_counts = BTreeMap::new();
        let mut reference_counts = BTreeMap::new();
        let mut release_unsettled_counts = BTreeMap::<_, BTreeMap<_, u32>>::new();
        for (binding, provider_hold) in candidates.iter().zip(provider_holds) {
            let provider_reason = provider_hold.map(|hold| format!("provider_{hold:?}"));
            *provider_counts
                .entry(provider_reason.as_deref().unwrap_or("clear").to_owned())
                .or_insert(0_u32) += 1;
            let durable = if let Some(fixed) = &self.fixed_release {
                self.fixed_pin_disposition(&lease, binding, fixed, &mut reference_counts)
                    .await
            } else {
                self.durable_disposition(&lease, binding).await
            };
            let disposition = match durable {
                Ok(Disposition::Eligible) => {
                    provider_reason.map_or(Disposition::Eligible, Disposition::Held)
                }
                Ok(held) => held,
                Err(error) => {
                    tracing::warn!(%error, config_sha256 = %binding.config_sha256,
                        "native cold pool candidate evidence unavailable");
                    Disposition::Held("inconclusive".into())
                }
            };
            let reason = match disposition {
                Disposition::Eligible => {
                    if mode.allows(binding) && started < RETIREMENT_BATCH {
                        self.retire(provider, &lease, binding).await?;
                        started += 1;
                    }
                    "eligible".into()
                }
                Disposition::Held(reason) => reason,
                Disposition::ReleaseUnsettled(lanes) => {
                    for (lane, cause) in [("agent", lanes.agent), ("machine", lanes.machine)] {
                        if let Some(cause) = cause {
                            *release_unsettled_counts
                                .entry(lane)
                                .or_default()
                                .entry(cause.as_str())
                                .or_default() += 1;
                        }
                    }
                    "ReleaseUnsettled".into()
                }
            };
            *counts.entry(reason).or_insert(0_u32) += 1;
        }
        let after = if candidates.len() == DISCOVERY_BATCH {
            candidates.last().map(|binding| binding.name.as_str())
        } else {
            None
        };
        self.store.advance(&lease, after).await?;
        tracing::info!(
            ?counts,
            ?provider_counts,
            ?reference_counts,
            ?release_unsettled_counts,
            discovery_only = mode == (MutationMode::Discovery {}),
            "classified native cold pool definitions"
        );
        Ok(())
    }

    async fn disposition(
        &self,
        provider: &dyn NativePoolControl,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        resuming: bool,
    ) -> Result<Disposition, SweepError> {
        let durable = self.durable_disposition(lease, binding).await?;
        if durable != Disposition::Eligible {
            return Ok(durable);
        }
        if let Some(hold) = provider
            .cold_pool_hold(binding, created_before(lease), resuming)
            .await?
        {
            return Ok(Disposition::Held(format!("provider_{hold:?}")));
        }
        Ok(Disposition::Eligible)
    }

    async fn durable_disposition(
        &self,
        lease: &SweepLease,
        binding: &NativePoolBinding,
    ) -> Result<Disposition, SweepError> {
        if self.canaries.protects_cold_pool(&binding.spec) {
            return Ok(Disposition::Held("configured_canary".into()));
        }
        if let Some(hold) = self.store.durable_hold(lease, binding).await? {
            return Ok(hold.into());
        }
        Ok(Disposition::Eligible)
    }

    async fn fixed_pin_disposition(
        &self,
        lease: &SweepLease,
        binding: &NativePoolBinding,
        fixed: &ReleasedRuntime,
        reference_counts: &mut BTreeMap<String, u32>,
    ) -> Result<Disposition, SweepError> {
        let reference = self.store.reference_hold(binding).await;
        let reason = match &reference {
            Ok(Some(hold)) => format!("{hold:?}"),
            Ok(None) => "clear".into(),
            Err(error) => {
                tracing::warn!(%error, config_sha256 = %binding.config_sha256,
                    "native cold pool reference evidence unavailable");
                "inconclusive".into()
            }
        };
        *reference_counts.entry(reason).or_default() += 1;

        if let Some(hold) = self.store.release_evidence_hold(lease, binding).await? {
            return Ok(hold.into());
        }
        let image = &binding.spec.image.uri;
        if same_image(&fixed.agent, image)
            || fixed
                .machine
                .as_ref()
                .is_some_and(|pin| same_image(pin, image))
        {
            return Ok(Hold::ReleaseSelected.into());
        }
        if self.canaries.protects_cold_pool(&binding.spec) {
            return Ok(Disposition::Held("configured_canary".into()));
        }
        Ok(reference?.map_or(Disposition::Eligible, Disposition::from))
    }

    async fn retire(
        &self,
        provider: &dyn NativePoolControl,
        lease: &SweepLease,
        binding: &NativePoolBinding,
    ) -> Result<(), SweepError> {
        let guard = MutationGuard {
            worker: self,
            lease,
        };
        if !guard.allows(binding).await? {
            return Ok(());
        }
        let Some(mut row) = self.store.claim_retirement(lease, binding).await? else {
            return Ok(());
        };
        if row.phase == Phase::Marking {
            let eligible =
                self.disposition(provider, lease, binding, true).await? == Disposition::Eligible;
            if !eligible
                || !self.store.current(lease).await?
                || !provider
                    .begin_cold_retirement(binding, created_before(lease), &guard)
                    .await?
            {
                self.store.record(&row, Phase::Marking, true).await?;
                return Ok(());
            }
            if !self.store.record(&row, Phase::Removing, false).await? {
                return Ok(());
            }
            row.phase = Phase::Removing;
        }
        if self.disposition(provider, lease, binding, true).await? != Disposition::Eligible
            || !self.store.current(lease).await?
        {
            self.store.record(&row, Phase::Removing, true).await?;
            return Ok(());
        }
        let outcome = provider.retire_cold_pool_outcome(binding, &guard).await?;
        if outcome == NativePoolRetirement::Removed {
            if self.store.record(&row, Phase::Complete, false).await? {
                tracing::info!(config_sha256 = %binding.config_sha256,
                    "native cold pool definitions removed");
            }
        } else {
            self.store.record(&row, Phase::Removing, true).await?;
        }
        Ok(())
    }
}

fn created_before(lease: &SweepLease) -> i64 {
    lease.started_at_seconds() - RELEASE_SETTLE.as_secs() as i64
}

#[cfg(test)]
mod tests;
