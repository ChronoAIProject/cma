use std::{ops::Deref, sync::Arc, time::Duration};

use super::{AgentCommandStore, CommandReservation, FundingAdmissionAttempt};

/// Release the local writer on cancellation. The durable lease handles a
/// process crash or an unacknowledged cleanup transaction.
pub(in super::super) struct FundingAttemptGuard {
    store: Arc<dyn AgentCommandStore>,
    request: CommandReservation,
    attempt: FundingAdmissionAttempt,
    armed: bool,
}

impl FundingAttemptGuard {
    pub(super) fn new(
        store: Arc<dyn AgentCommandStore>,
        request: CommandReservation,
        attempt: FundingAdmissionAttempt,
    ) -> Self {
        Self {
            store,
            request,
            attempt,
            armed: true,
        }
    }

    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Deref for FundingAttemptGuard {
    type Target = FundingAdmissionAttempt;

    fn deref(&self) -> &Self::Target {
        &self.attempt
    }
}

impl Drop for FundingAttemptGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let store = self.store.clone();
        let request = self.request.clone();
        let attempt = self.attempt.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let result = tokio::time::timeout(
                    Duration::from_secs(5),
                    store.recover_funding_admission(&request, &attempt),
                )
                .await;
                if !matches!(result, Ok(Ok(()))) {
                    tracing::warn!(agent_hash = %request.admission_agent_hash(),
                        "Funding attempt cleanup deferred to durable lease recovery");
                }
            });
        }
    }
}
