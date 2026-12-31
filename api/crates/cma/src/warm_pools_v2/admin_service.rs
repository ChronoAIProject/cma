//! Operator administration of Warm Pool v2 targets (`PoolOp 4`).
//!
//! Reads join durable targets with the provider's watch cache and make no
//! provider request. Writes pass the three-state idempotency ledger: a fresh
//! or still-executing write answers 202, a settled replay 200, a reused key
//! with a different request 422, and a retired pool 410.
use std::sync::Arc;

use async_trait::async_trait;
use cma_pools::admin_view::{self, AdminWatch};
use layer1_public::rest::admin::warm_pools::{
    AdminPoolWriteOutcome, AdminWriteError, ConfigureWarmPoolBody, ReconcileWarmPoolBody,
    ResizeWarmPoolBody, WarmPoolAdministration, WarmPoolError, WarmPoolList, WarmPoolRuntime,
    WarmPoolView,
};
use layer2_core::operation_keys::ingress_payload_digest;
use layer2_core::warm_pool::{
    admit, LaneRelease, WarmPoolAdmissionDecision, WarmPoolAdmissionRequest,
    WarmPoolAdmissionState, WarmPoolLane, WarmPoolMode, WarmPoolStatus, MAX_TARGET_REPLICAS,
};
use layer2_core::{Caller, Capability};
use layer3_adapter::agent_sandbox::NativePoolSpec;

use super::ports::{
    now_ms, AdminAdmission, AdminPoolWrite, PoolControl, PoolObservation, PoolPlanner, PoolStore,
    PoolTargetRecord, PoolWake,
};
use super::release_source::{DesiredLaneRelease, ReleaseCapacity, ReleaseDesiredSource};

fn project(
    record: &PoolTargetRecord,
    observation: Option<PoolObservation>,
    lanes: &[LaneRelease],
) -> WarmPoolView {
    let target = &record.target;
    let spec = &record.configuration.spec;
    let watch = observation.map(|sample| AdminWatch {
        observed: sample.observed,
        desired: sample.desired_replicas,
        ready: sample.ready_replicas,
    });
    let view = admin_view::project(
        target,
        record.binding.is_some(),
        record.reconcile_requested,
        watch,
        record.last_reconciliation_failure.as_deref(),
        lanes,
    );
    WarmPoolView {
        id: target.pool_id.clone(),
        revision: record.revision,
        image: spec.image.uri.clone(),
        config_sha256: record.configuration.config_sha256.clone(),
        cpu_millis: spec.cpu_millis,
        memory_mib: spec.memory_mib,
        target_replicas: target.target_replicas,
        provider_target_replicas: view.provider_target,
        ready_replicas: view.ready,
        observed: view.observed,
        status: view.status.into(),
        retirement_status: view.retirement_status.map(str::to_owned),
        resource_name: record.binding.as_ref().map(|binding| binding.name.clone()),
        error: view.error.map(str::to_owned),
        reconciliation_failure: None,
        machine: target.lane_machine,
        current_runtime: Some(view.current_runtime),
    }
}

pub(crate) const CONFIGURE_ROUTE: &str = "admin.warm_pools.configure";
pub(crate) const RESIZE_ROUTE: &str = "admin.warm_pools.resize";
pub(crate) const RECONCILE_ROUTE: &str = "admin.warm_pools.reconcile";

pub(crate) struct WarmPoolV2Administration {
    store: Arc<dyn PoolStore>,
    control: Arc<dyn PoolControl>,
    source: Arc<dyn ReleaseDesiredSource>,
    planner: Arc<dyn PoolPlanner>,
    wake: Arc<dyn PoolWake>,
    member_id: String,
}

impl WarmPoolV2Administration {
    pub(crate) fn new(
        store: Arc<dyn PoolStore>,
        control: Arc<dyn PoolControl>,
        source: Arc<dyn ReleaseDesiredSource>,
        planner: Arc<dyn PoolPlanner>,
        wake: Arc<dyn PoolWake>,
        member_id: String,
    ) -> Self {
        Self {
            store,
            control,
            source,
            planner,
            wake,
            member_id,
        }
    }

    async fn lanes(&self) -> Result<Vec<LaneRelease>, WarmPoolError> {
        let buckets: Vec<u16> = WarmPoolLane::ALL
            .into_iter()
            .map(WarmPoolLane::shard_id)
            .collect();
        self.store
            .lane_releases(&buckets)
            .await
            .map_err(|_| WarmPoolError::Unavailable)
    }

    async fn desired(
        &self,
        lane: WarmPoolLane,
    ) -> Result<Option<DesiredLaneRelease>, WarmPoolError> {
        self.source
            .desired_for_lane(lane)
            .await
            .map_err(|_| WarmPoolError::Unavailable)
    }

    fn view(&self, record: &PoolTargetRecord, lanes: &[LaneRelease]) -> WarmPoolView {
        project(record, self.control.observe(&record.target.pool_id), lanes)
    }

    /// An active lane default the provider observes, and whether it has a Ready spare.
    fn lane_capacity(&self, lanes: &[LaneRelease], lane: WarmPoolLane) -> (Option<String>, bool) {
        let Some(pool_id) = lanes
            .iter()
            .find(|release| release.lane == lane)
            .and_then(|release| release.active_default_pool_id.clone())
        else {
            return (None, false);
        };
        match self.control.observe(&pool_id) {
            Some(observed) if observed.observed && !observed.deleting => {
                let claimable = observed.ready_replicas > 0;
                (Some(pool_id), claimable)
            }
            _ => (None, false),
        }
    }

    async fn admit_write(
        &self,
        write: AdminPoolWrite,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        let admission = self
            .store
            .admit_admin_write(&write, &|id| {
                self.control
                    .observe(id)
                    .filter(|o| o.observed && !o.deleting)
                    .map(|o| o.ready_replicas)
            })
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        match admission {
            AdminAdmission::Written {
                record,
                status,
                disabled_pool,
                replay,
            } => {
                if !replay {
                    self.wake.pool_committed(&record.target.pool_id);
                    if let Some(old) = &disabled_pool {
                        self.wake.pool_committed(&old.id);
                    }
                    if write.target_replicas.is_some() {
                        self.wake.lane_committed(record.target.lane());
                        self.wake.prepared_cutover(record.target.lane());
                    }
                }
                let pool = if write.route == CONFIGURE_ROUTE {
                    // This receipt describes the selection at its commit, including on replay.
                    let mut view = project(&record, None, &[]);
                    view.current_runtime = Some(true);
                    view
                } else {
                    self.view(&record, &self.lanes().await.unwrap_or_default())
                };
                Ok(AdminPoolWriteOutcome {
                    pool,
                    status,
                    disabled_pool,
                })
            }
            AdminAdmission::PayloadMismatch => Err(AdminWriteError::IdempotencyKeyReused),
            AdminAdmission::Ambiguous => Err(WarmPoolError::Ambiguous.into()),
            AdminAdmission::RevisionConflict => Err(WarmPoolError::Conflict.into()),
            AdminAdmission::NotWritable(status) => Err(lifecycle_refusal(
                status,
                WarmPoolMode::LaneDefault,
                write.target_replicas.unwrap_or(0),
            )),
            AdminAdmission::NotFound => Err(WarmPoolError::NotFound.into()),
        }
    }

    async fn keyed_write(
        &self,
        caller: &Caller,
        route: &'static str,
        key: Option<&str>,
        id: &str,
        target_replicas: Option<u32>,
        expected_revision: u64,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        authorize(caller)?;
        if id.is_empty() {
            return Err(WarmPoolError::NotFound.into());
        }
        if target_replicas.is_some_and(|replicas| replicas > MAX_TARGET_REPLICAS) {
            return Err(WarmPoolError::Invalid.into());
        }
        let payload = format!("{route}\n{id}\n{target_replicas:?}\n{expected_revision}");
        let write = AdminPoolWrite {
            caller_subject: caller.subject.as_str().to_owned(),
            route,
            idempotency_key: key.map(str::to_owned),
            payload_digest: ingress_payload_digest(payload.as_bytes()),
            pool_id: id.to_owned(),
            lane: WarmPoolLane::Agent,
            target_replicas,
            configuration: None,
            isolation_profile_sha256: String::new(),
            expected_revision: Some(expected_revision),
            owner_member: self.member_id.clone(),
            now_ms: now_ms(),
        };
        self.admit_write(write).await
    }
}

fn authorize(caller: &Caller) -> Result<(), WarmPoolError> {
    caller
        .require(Capability::ConfigurePlatform)
        .map_err(|_| WarmPoolError::Forbidden)
}

/// Map a lifecycle refusal through the domain admission table.
pub(crate) fn lifecycle_refusal(
    status: WarmPoolStatus,
    mode: WarmPoolMode,
    target_replicas: u32,
) -> AdminWriteError {
    let decision = admit(
        WarmPoolAdmissionState::new(status, mode),
        WarmPoolAdmissionRequest::Resize { target_replicas },
    );
    match decision {
        WarmPoolAdmissionDecision::Gone410 => AdminWriteError::Gone,
        _ => AdminWriteError::Pool(WarmPoolError::Conflict),
    }
}

#[async_trait]
impl WarmPoolAdministration for WarmPoolV2Administration {
    async fn list(&self, caller: &Caller) -> Result<WarmPoolList, WarmPoolError> {
        authorize(caller)?;
        let (records, lanes) = self
            .store
            .admin_inventory()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        let (default_capacity_pool_id, default_claimable) =
            self.lane_capacity(&lanes, WarmPoolLane::Agent);
        let (machine_capacity_pool_id, machine_claimable) =
            self.lane_capacity(&lanes, WarmPoolLane::Machine);
        let lane_view = |lane| {
            let release = lanes
                .iter()
                .find(|state| state.lane == lane)
                .ok_or(WarmPoolError::Unavailable)?;
            let selected = release
                .active_default_pool_id
                .as_ref()
                .map(|id| {
                    records
                        .iter()
                        .find(|r| {
                            &r.target.pool_id == id
                                && r.target.lane() == lane
                                && r.target.mode == WarmPoolMode::LaneDefault
                                && release.active_image.as_deref()
                                    == Some(r.configuration.spec.image.uri.as_str())
                                && matches!(
                                    r.target.status,
                                    WarmPoolStatus::Active | WarmPoolStatus::Preparing
                                )
                        })
                        .ok_or(WarmPoolError::Unavailable)
                })
                .transpose()?;
            let capacity = selected.map(|row| layer3_adapter::SandboxCapacity {
                cpu_millis: row.configuration.spec.cpu_millis,
                memory_mib: row.configuration.spec.memory_mib,
            });
            if let Some(enabled) = selected.filter(|r| r.target.target_replicas > 0) {
                return Ok((Some(enabled.target.pool_id.clone()), capacity));
            }
            if records.iter().any(|r| {
                r.target.lane() == lane
                    && r.target.mode == WarmPoolMode::OperatorCustom
                    && r.target.target_replicas > 0
                    && matches!(
                        r.target.status,
                        WarmPoolStatus::Active | WarmPoolStatus::Preparing
                    )
                    && release
                        .active_image
                        .as_ref()
                        .is_none_or(|image| &r.configuration.spec.image.uri == image)
            }) {
                return Err(WarmPoolError::Ambiguous);
            }
            Ok((None, capacity))
        };
        let (default_selectable_pool_id, agent_size) = lane_view(WarmPoolLane::Agent)?;
        let (machine_selectable_pool_id, machine_size) = lane_view(WarmPoolLane::Machine)?;
        let desired = |lane, size| {
            self.source
                .desired_for_lane_generation(lane, 0, ReleaseCapacity::Inventory(size))
        };
        let (agent, machine) = tokio::try_join!(
            desired(WarmPoolLane::Agent, agent_size),
            desired(WarmPoolLane::Machine, machine_size),
        )
        .map_err(|_| WarmPoolError::Unavailable)?;
        let default_claimable = default_claimable && default_selectable_pool_id.is_some();
        let machine_claimable = machine_claimable && machine_selectable_pool_id.is_some();
        Ok(WarmPoolList {
            default_selectable_pool_id,
            machine_selectable_pool_id,
            items: records
                .iter()
                .map(|record| self.view(record, &lanes))
                .collect(),
            default_image: agent
                .as_ref()
                .map_or_else(String::new, |desired| desired.image.clone()),
            default_cpu_millis: agent
                .as_ref()
                .map_or(0, |desired| desired.configuration.spec.cpu_millis),
            default_memory_mib: agent
                .as_ref()
                .map_or(0, |desired| desired.configuration.spec.memory_mib),
            default_config_sha256: agent.as_ref().map(|desired| desired.pool_id.clone()),
            available: true,
            machine_image: machine.as_ref().map(|desired| desired.image.clone()),
            machine_config_sha256: machine.as_ref().map(|desired| desired.pool_id.clone()),
            default_claim_pool_id: default_capacity_pool_id
                .clone()
                .filter(|_| default_claimable),
            machine_claim_pool_id: machine_capacity_pool_id
                .clone()
                .filter(|_| machine_claimable),
            default_capacity_pool_id,
            machine_capacity_pool_id,
            runtime_versions: Vec::new(),
        })
    }

    async fn configure_outcome(
        &self,
        caller: &Caller,
        key: &str,
        body: ConfigureWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        authorize(caller)?;
        if body.target_replicas == 0
            || body.target_replicas > MAX_TARGET_REPLICAS
            || body.cpu_millis == 0
            || body.memory_mib == 0
        {
            return Err(WarmPoolError::Invalid.into());
        }
        let lane = match body.runtime {
            WarmPoolRuntime::Standard => WarmPoolLane::Agent,
            WarmPoolRuntime::Machine => WarmPoolLane::Machine,
        };
        let release = self
            .lanes()
            .await?
            .into_iter()
            .find(|r| r.lane == lane)
            .ok_or(WarmPoolError::Unavailable)?;
        let current = match release.active_default_pool_id.as_deref() {
            Some(id) => Some(
                self.store
                    .pool_target(id)
                    .await
                    .map_err(|_| WarmPoolError::Unavailable)?
                    .ok_or(WarmPoolError::Unavailable)?,
            ),
            None => None,
        };
        // During an image release the operator edits the serving lane, including its home policy.
        let base = match &current {
            Some(record) => record.configuration.spec.clone(),
            None => {
                self.desired(lane)
                    .await?
                    .ok_or(WarmPoolError::Unavailable)?
                    .configuration
                    .spec
            }
        };
        let spec = NativePoolSpec {
            cpu_millis: body.cpu_millis,
            memory_mib: body.memory_mib,
            generation: 0,
            ..base
        };
        let mut planned = self
            .planner
            .plan(&spec)
            .map_err(|_| WarmPoolError::Invalid)?;
        if let Some(current) = current.filter(|r| {
            r.configuration.spec.same_logical_shape(&spec)
                && r.configuration.pod_policy == planned.configuration.pod_policy
        }) {
            planned.configuration = current.configuration;
        } else {
            // Pool identities are immutable across retirement and can also belong to another lane.
            for generation in 1..=1024 {
                match self
                    .store
                    .pool_target(&planned.configuration.config_sha256)
                    .await
                    .map_err(|_| WarmPoolError::Unavailable)?
                {
                    None => break,
                    Some(row)
                        if row.target.lane() == lane
                            && matches!(
                                row.target.status,
                                WarmPoolStatus::Preparing | WarmPoolStatus::Active
                            )
                            && row.configuration == planned.configuration =>
                    {
                        break
                    }
                    Some(_) => {}
                }
                if generation == 1024 {
                    return Err(WarmPoolError::Conflict.into());
                }
                planned = self
                    .planner
                    .plan(&spec.with_generation(generation))
                    .map_err(|_| WarmPoolError::Invalid)?;
            }
        }
        let mut payload = format!(
            "{CONFIGURE_ROUTE}\n{}\n{}\n{}",
            body.cpu_millis, body.memory_mib, body.target_replicas
        );
        // Keep existing Standard receipts replayable.
        if lane.is_machine() {
            payload.push_str("\nmachine");
        }
        let write = AdminPoolWrite {
            caller_subject: caller.subject.as_str().to_owned(),
            route: CONFIGURE_ROUTE,
            idempotency_key: Some(key.to_owned()),
            payload_digest: ingress_payload_digest(payload.as_bytes()),
            pool_id: planned.configuration.config_sha256.clone(),
            lane,
            configuration: Some(planned.configuration),
            isolation_profile_sha256: planned.isolation_profile_sha256,
            target_replicas: Some(body.target_replicas),
            expected_revision: None,
            owner_member: self.member_id.clone(),
            now_ms: now_ms(),
        };
        self.admit_write(write).await
    }

    async fn resize_outcome(
        &self,
        caller: &Caller,
        key: Option<&str>,
        id: &str,
        body: ResizeWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        self.keyed_write(
            caller,
            RESIZE_ROUTE,
            key,
            id,
            Some(body.target_replicas),
            body.expected_revision,
        )
        .await
    }

    async fn reconcile_outcome(
        &self,
        caller: &Caller,
        key: Option<&str>,
        id: &str,
        body: ReconcileWarmPoolBody,
    ) -> Result<AdminPoolWriteOutcome, AdminWriteError> {
        self.keyed_write(
            caller,
            RECONCILE_ROUTE,
            key,
            id,
            None,
            body.expected_revision,
        )
        .await
    }
}
