//! Execute one fenced prepared reservation transition.
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::{SandboxStoreError, WarmSandboxState};
use layer2_core::{now_rfc3339, rfc3339_at, SandboxId};
use layer3_adapter::{HomeVolumeRequest, RuntimeProvisionRequest, SandboxAdapter};
use tokio::time::MissedTickBehavior;

use super as preparation;
use crate::store::{
    native_prepared::{NativePreparedClaim, NativePreparedPlan},
    MongoSandboxStore,
};

pub(crate) struct PreparedReservationRunner {
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    deployment_id: String,
}

impl PreparedReservationRunner {
    pub(crate) fn new(adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>, deployment_id: impl Into<String>) -> Self {
        Self {
            adapter,
            deployment_id: deployment_id.into(),
        }
    }

    pub(crate) async fn reserve_home_request(
        &self,
        sandbox: &SandboxId,
        plan: &NativePreparedPlan,
    ) -> layer3_adapter::Result<HomeVolumeRequest> {
        let mut spec = super::super::runtime_mapping::environment_spec(
            sandbox,
            &plan.warm_plan().profile,
            &plan.warm_plan().reaches,
            &self.deployment_id,
        );
        spec.runtime_image = Some(plan.warm_plan().runtime_version.clone());
        let home = layer2_core::sandbox::SandboxHome::reserve(sandbox, plan.home_policy.clone())
            .map_err(|error| super::rejected(&error.to_string()))?;
        let scoped = self
            .adapter
            .reserve_home_request(&RuntimeProvisionRequest::new(1, spec), &home.request)
            .await?;
        if scoped.scope.is_none()
            || scoped.sandbox_id != home.request.sandbox_id
            || scoped.policy != home.request.policy
            || scoped.volume_id != home.request.volume_id
        {
            return Err(super::rejected(
                "prepared Home allocation authority differs from the plan",
            ));
        }
        Ok(scoped)
    }

    pub(crate) async fn run_claim(
        &self,
        store: &MongoSandboxStore,
        claim: NativePreparedClaim,
    ) -> Result<(), SandboxStoreError> {
        let operation = async {
            if claim.record.state == WarmSandboxState::Retiring {
                preparation::retire_step(self.adapter.as_ref(), &claim.record)
                    .await
                    .map(|next| (next, None))
            } else {
                preparation::prepare_claim(
                    self.adapter.as_ref(),
                    &self.deployment_id,
                    &claim.record,
                    &claim.plan.home_policy,
                    preparation::PreparationAuthority {
                        operation_id: claim.operation_id(),
                        originating_fence: claim.originating_fence(),
                        write_fence: claim.claim_fence(),
                    },
                    claim.workspace_proof.clone(),
                )
                .await
            }
        };
        tokio::pin!(operation);
        let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let result = loop {
            tokio::select! {
                biased;
                // The immediate first tick validates the claim before any
                // provider effect. Failed or uncertain renewal cancels work.
                _ = heartbeat.tick() => tokio::time::timeout(
                    Duration::from_secs(5),
                    store.renew_native_prepared_work(&claim, &after(60)),
                ).await.map_err(|_| SandboxStoreError::Unavailable(
                    "native preparation lease renewal timed out".into(),
                ))??,
                result = &mut operation => break result,
            }
        };
        let failed = result.is_err();
        let (next, proof, delay) =
            super::complete_step(&claim.record, claim.workspace_proof.as_ref(), result);
        if failed
            && next.state == WarmSandboxState::Retiring
            && claim.record.state != WarmSandboxState::Ready
        {
            preparation::release_idle_transport(self.adapter.as_ref(), &next).await;
        }
        store
            .finish_native_prepared_work_with_proof(
                &claim,
                next,
                proof,
                &now_rfc3339(),
                &after(delay),
            )
            .await
    }
}

fn after(seconds: u64) -> String {
    rfc3339_at(SystemTime::now() + Duration::from_secs(seconds))
}
