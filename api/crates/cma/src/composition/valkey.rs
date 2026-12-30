//! Optional transport wiring for the post-commit wake trial.

use crate::{agent_manager::relay::WakeAfterCommit, shutdown::ShutdownCoordinator};
use cma_kit_redis::{WakeConfig, WakeDriver};

pub(super) struct ValkeyWake {
    wake: WakeAfterCommit,
    driver: WakeDriver,
}

impl ValkeyWake {
    // formal: blocked — Redis IntoConnectionInfo and std OnceLock supply the
    // client and optional installation. The kit checks the endpoint and scope.
    pub(super) fn assemble(
        endpoint: Option<&str>,
        deployment: &str,
        wake: &WakeAfterCommit,
    ) -> Option<Self> {
        let endpoint = endpoint?;
        let config = match WakeConfig::parse(endpoint, deployment) {
            Ok(config) => config,
            Err(_) => {
                tracing::warn!("Optional wake transport configuration was refused");
                return None;
            }
        };
        let driver = wake.install_valkey(config)?;
        Some(Self {
            wake: wake.clone(),
            driver,
        })
    }

    // formal: blocked — Tokio runs the optional driver; local_wake checks
    // delivery using the live placement before any scheduler is notified.
    pub(super) fn register(self, shutdown: &mut ShutdownCoordinator) {
        let stop = shutdown.subscribe();
        shutdown.push(
            "valkey_wake",
            tokio::spawn(async move {
                self.driver
                    .run(
                        |event| self.wake.receive_valkey(event),
                        crate::shutdown::signalled(stop),
                    )
                    .await;
            }),
        );
    }
}
