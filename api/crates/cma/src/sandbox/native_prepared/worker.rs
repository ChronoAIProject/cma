//! Execute one fenced prepared reservation transition.
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::{SandboxStoreError, WarmSandboxState};
use layer2_core::{now_rfc3339, rfc3339_at};
use layer3_adapter::SandboxAdapter;
use tokio::time::MissedTickBehavior;

use super::super as preparation;
use crate::store::{native_prepared::NativePreparedClaim, MongoSandboxStore};

pub(crate) struct PreparedReservationRunner {
    adapter: Arc<dyn SandboxAdapter>,
    deployment_id: String,
}

impl PreparedReservationRunner {
    pub(crate) fn new(adapter: Arc<dyn SandboxAdapter>, deployment_id: impl Into<String>) -> Self {
        Self {
            adapter,
            deployment_id: deployment_id.into(),
        }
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
        let (next, proof, delay) =
            preparation::complete_step(&claim.record, claim.workspace_proof.as_ref(), result);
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
