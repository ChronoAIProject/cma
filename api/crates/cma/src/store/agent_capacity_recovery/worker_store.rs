//! Request-scoped production port; every operation reauthorizes the caller.
use super::service::RecoveryService;
use cma_core_store::agent_capacity_recovery::worker::{self, AcceptedWork};
use layer2_core::{
    sandbox::agent_capacity_recovery::{
        activation::RecoveryActivation,
        ports::{CapacityRecoveryRuntime, ClaimOutcome, CommitOutcome, RecoveryError},
        state::{RecoveryClaim, RecoveryConfirmation, RecoveryRequest, RecoveryWork},
    },
    Caller,
};

struct AuthorizedWork<'a> {
    service: &'a RecoveryService,
    caller: &'a Caller,
}

impl RecoveryService {
    pub(crate) async fn run_one<R: CapacityRecoveryRuntime>(
        &self,
        runtime: &R,
        caller: &Caller,
        request: &RecoveryRequest,
        holder: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        let service = self;
        worker::run(
            &AuthorizedWork { service, caller },
            runtime,
            request,
            holder,
            std::time::SystemTime::now(),
        )
        .await
    }
}

#[async_trait::async_trait]
impl AcceptedWork for AuthorizedWork<'_> {
    async fn claim(
        &self,
        request: &RecoveryRequest,
        holder: &str,
        now: &str,
        expires: &str,
    ) -> Result<ClaimOutcome, RecoveryError> {
        self.service
            .claim(self.caller, request, holder, now, expires)
            .await
    }
    async fn complete(
        &self,
        claim: &RecoveryClaim,
        confirmation: &RecoveryConfirmation,
        now: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.service
            .complete(self.caller, claim, confirmation, now)
            .await
    }
    async fn retry(
        &self,
        claim: &RecoveryClaim,
        now: &str,
        retry_at: &str,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.service.retry(self.caller, claim, now, retry_at).await
    }
    async fn reconcile(
        &self,
        expected: &RecoveryWork,
    ) -> Result<CommitOutcome<RecoveryWork>, RecoveryError> {
        self.service.reconcile(self.caller, expected).await
    }
    async fn activation(
        &self,
        completed: &RecoveryWork,
    ) -> Result<RecoveryActivation, RecoveryError> {
        self.service.activation(self.caller, completed).await
    }
    async fn require_activation(&self, completed: &RecoveryWork) -> Result<(), RecoveryError> {
        self.service
            .require_activation(self.caller, completed)
            .await
    }
}
