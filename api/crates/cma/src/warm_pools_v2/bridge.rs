//! Connects Warm Pool v2 controllers to the
//! Layer 3 pool port, `AgentSandboxPools` planning, and
//! post-commit shard wakeups (`WakeAfterCommit`).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use layer2_core::warm_pool::WarmPoolLane;
use layer3_adapter::agent_sandbox::{
    isolation_profile_sha256, unrestricted_isolation_profile_sha256, AgentSandboxPools,
    NativePoolBinding, NativePoolControlV2, NativePoolSpec, PoolFenceMetadata, PoolReconcileSpec,
    PoolReconcileTrace, PoolRemovalStatus,
};
use layer3_adapter::AdapterError;
use tokio::sync::Notify;

use super::ports::{
    PlannedPool, PoolControl, PoolControlError, PoolObservation, PoolPlanner, PoolReconcile,
    PoolRemoval, PoolWake, WarmPoolV2Error,
};
use crate::agent_manager::relay::WakeAfterCommit;

/// Adapts `layer3_adapter::agent_sandbox::NativePoolControlV2` to
/// the controller's `PoolControl` port.
pub(crate) struct Layer3PoolControlBridge {
    inner: Arc<dyn NativePoolControlV2>,
}

impl Layer3PoolControlBridge {
    pub(crate) fn new(inner: Arc<dyn NativePoolControlV2>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl PoolControl for Layer3PoolControlBridge {
    fn observe_with_binding(
        &self,
        pool_id: &str,
        binding: Option<&NativePoolBinding>,
    ) -> Option<PoolObservation> {
        let view = self.inner.get_cached_pool(pool_id)?;
        Some(PoolObservation {
            matches_binding: binding == Some(&view.status.binding),
            desired_replicas: view.status.desired_replicas,
            ready_replicas: view.status.ready_replicas,
            observed: view.status.observed,
            deleting: view.is_terminating(),
            op_fence: view.op_fence,
        })
    }

    async fn confirm_bound_zero(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<bool, WarmPoolV2Error> {
        self.inner
            .confirm_bound_zero(binding)
            .await
            .map_err(|error| WarmPoolV2Error::Source(error.to_string()))
    }

    fn changed(&self) -> Option<Arc<Notify>> {
        self.inner.watch_changed()
    }

    async fn wait_initial_sync(&self, budget: Duration) -> bool {
        match self.inner.reflector_cache() {
            Some(cache) => cache.wait_initial_sync(budget).await,
            None => self.inner.inventory_cached().is_some(),
        }
    }

    async fn reconcile(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError> {
        let spec = PoolReconcileSpec {
            config_sha256: request.pool_id.clone(),
            spec: request.configuration.spec.clone(),
            pod_policy: request.configuration.pod_policy.clone(),
            target_replicas: request.target_replicas,
            fence: PoolFenceMetadata {
                op_id: request.op_id.clone(),
                op_fence: request.op_fence,
                release_seq: request.release_seq,
            },
        };
        match self.inner.reconcile_pool_target_v2(&spec, trace).await {
            Ok(status) => Ok(status.binding),
            Err(AdapterError::NativePoolTargetSuperseded) => Err(PoolControlError::Superseded),
            Err(error) => Err(PoolControlError::Unavailable(error.to_string())),
        }
    }

    async fn retire(
        &self,
        pool_id: &str,
        expected_pool_uid: Option<&str>,
        expected_template_uid: Option<&str>,
    ) -> Result<PoolRemoval, PoolControlError> {
        match self
            .inner
            .retire_pool_v2(pool_id, expected_pool_uid, expected_template_uid)
            .await
        {
            Ok(PoolRemovalStatus::PendingPoolDeletion) => Ok(PoolRemoval::PendingPoolDeletion),
            Ok(PoolRemovalStatus::PendingTemplateDeletion) => {
                Ok(PoolRemoval::PendingTemplateDeletion)
            }
            Ok(PoolRemovalStatus::Removed) => Ok(PoolRemoval::Removed),
            Err(AdapterError::NativePoolTargetSuperseded) => Err(PoolControlError::Superseded),
            Err(error) => Err(PoolControlError::Unavailable(error.to_string())),
        }
    }
}

impl PoolPlanner for AgentSandboxPools {
    fn plan(&self, spec: &NativePoolSpec) -> Result<PlannedPool, WarmPoolV2Error> {
        let configuration = AgentSandboxPools::plan(self, spec)
            .map_err(|error| WarmPoolV2Error::Plan(error.to_string()))?;
        let isolation_profile_sha256 = match &configuration.pod_policy.template_network_policy {
            Some(policy) => isolation_profile_sha256(policy)
                .map_err(|error| WarmPoolV2Error::Plan(error.to_string()))?,
            None => unrestricted_isolation_profile_sha256(),
        };
        Ok(PlannedPool {
            configuration,
            isolation_profile_sha256,
        })
    }
}

impl PoolWake for WakeAfterCommit {
    fn pool_committed(&self, pool_id: &str) {
        self.warm_pool_committed(pool_id);
    }

    fn lane_committed(&self, lane: WarmPoolLane) {
        WakeAfterCommit::lane_committed(self, lane);
    }

    fn prepared_cutover(&self, lane: WarmPoolLane) {
        WakeAfterCommit::prepared_cutover(self, lane);
    }
}
