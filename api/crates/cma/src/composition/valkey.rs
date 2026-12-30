//! Optional transport wiring for the post-commit wake trial.

use crate::{agent_manager::relay::WakeAfterCommit, shutdown::ShutdownCoordinator};
use cma_kit_redis::{WakeConfig, WakeDriver};

pub(super) struct ValkeyWake {
    wake: WakeAfterCommit,
    driver: WakeDriver,
}

impl ValkeyWake {
    // formal: blocked — Redis IntoConnectionInfo and std OnceLock supply the client and optional installation. The kit checks the endpoint and scope. | composition::valkey::tests::valkey_driver_is_optional_and_joins_shutdown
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

    // formal: blocked — Tokio runs the optional driver and ShutdownCoordinator joins it after signaling. local_wake checks live placement before notification. | composition::valkey::tests::valkey_driver_is_optional_and_joins_shutdown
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_manager::shard_router::DispatchRouting;
    use cma_kit_redis::AddressPart;
    use std::sync::Arc;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn valkey_driver_is_optional_and_joins_shutdown() {
        let member = "standalone-fixture".to_owned();
        let (_, routing) = DispatchRouting::standalone(member.clone());
        let lanes = std::array::from_fn(|_| Arc::new(Notify::new()));
        let lane = Arc::downgrade(&lanes[0]);
        let wake = WakeAfterCommit::with_lanes(routing, member.clone(), lanes);
        let endpoint = "redis://127.0.0.1:6380";
        assert!(ValkeyWake::assemble(None, "wake-test", &wake).is_none());
        assert!(ValkeyWake::assemble(Some("invalid"), "wake-test", &wake).is_none());
        assert!(ValkeyWake::assemble(Some(endpoint), "wake-test", &wake).is_none());

        let config = WakeConfig::parse(endpoint, "wake-test").unwrap();
        let recipient = AddressPart::parse(&member).unwrap();
        let (_, driver) = config.wake_pair(recipient, 8);
        let mut shutdown = ShutdownCoordinator::new();
        ValkeyWake { wake, driver }.register(&mut shutdown);
        assert!(lane.upgrade().is_some());
        assert_eq!(shutdown.drain().await, 0);
        assert!(lane.upgrade().is_none());
    }
}
