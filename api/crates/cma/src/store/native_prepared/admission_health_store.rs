//! Native storage and runner adapters for admission-triggered Ready refresh.

use std::time::SystemTime;

use cma_pools::prepared_ready_health::{
    install_prepared_ready_health, request_prepared_ready_health, ReadyHealthResult,
    READY_HEALTH_LEASE,
};
use layer2_core::{now_rfc3339, rfc3339_at};

use super::{MongoSandboxStore, ReadyProofRequest};
use crate::sandbox::native_prepared::PreparedReservationRunner;

impl MongoSandboxStore {
    // formal: no decision — Forward the runner to the Pools single-install API.
    pub(crate) fn install_prepared_ready_health(&self, runner: PreparedReservationRunner) -> bool {
        install_prepared_ready_health(&self.prepared_health, runner)
    }

    // formal: blocked — Supply the existing clock, claim and runner effects to Pools. | tokio::spawn and MongoDB | cma_pools::prepared_ready_health::ready_health_step keeps the claimed value and decides whether to run. | sandbox::worker_tests::native_pool_tests::native_prepared_tests::native_prepared_cold_am_tests::v2_ready_tests::production_admission_refreshes_available_ready_while_another_is_leased
    pub(in crate::store) fn request_prepared_ready_health(&self, expected: ReadyProofRequest) {
        let store = self.clone();
        tokio::spawn(async move {
            let result = request_prepared_ready_health(
                store.prepared_health.get(),
                || async {
                    let at = now_rfc3339();
                    let until = rfc3339_at(SystemTime::now() + READY_HEALTH_LEASE);
                    store
                        .claim_prepared_ready_health(&at, &until, &expected)
                        .await
                },
                |runner, claim| runner.run_claim(&store, claim),
            )
            .await;

            match result {
                ReadyHealthResult::Quiet => {}
                ReadyHealthResult::ClaimFailed(error) => {
                    tracing::debug!(%error, "prepared admission health claim deferred");
                }
                ReadyHealthResult::PublicationFailed(error) => {
                    tracing::debug!(%error, "prepared admission health publication deferred");
                }
            }
        });
    }
}
