//! Renew stale Ready proof only in response to an eligible admission.
use std::time::{Duration, SystemTime};

use layer2_core::{now_rfc3339, rfc3339_at};

use super::{MongoSandboxStore, ReadyProofRequest};
use crate::sandbox::native_prepared::worker_v2::PreparedReservationRunner;

impl MongoSandboxStore {
    pub(crate) fn install_prepared_ready_health(&self, runner: PreparedReservationRunner) -> bool {
        self.prepared_health.set(runner).is_ok()
    }

    pub(in crate::store) fn request_prepared_ready_health(&self, expected: ReadyProofRequest) {
        let store = self.clone();
        tokio::spawn(async move {
            let Some(runner) = store.prepared_health.get() else {
                return;
            };
            let at = now_rfc3339();
            let until = rfc3339_at(SystemTime::now() + Duration::from_secs(60));
            match store
                .claim_prepared_ready_health(&at, &until, &expected)
                .await
            {
                Ok(Some(claim)) => {
                    if let Err(error) = runner.run_claim(&store, claim).await {
                        tracing::debug!(%error, "prepared admission health publication deferred");
                    }
                }
                Ok(None) => {}
                Err(error) => tracing::debug!(%error, "prepared admission health claim deferred"),
            }
        });
    }
}
