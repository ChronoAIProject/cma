use super::*;
use crate::sandbox::worker::{
    credential_rotation::CredentialReceiverProof, ClaimSlot, WORK_BATCH_SIZE,
};
use cma_sandbox_ops::credential_delivery::{self, CredentialDeliveryPort};
use layer2_core::sandbox::Sandbox;

pub(in crate::sandbox::worker) struct RegisteredCredentialReceiver {
    store: Arc<MongoSandboxStore>,
    custody: Arc<dyn SandboxReceiverCustody>,
    cursor: AsyncMutex<Option<ScopedCursor<SandboxId>>>,
}

impl RegisteredCredentialReceiver {
    pub(super) fn new(
        store: Arc<MongoSandboxStore>,
        custody: Arc<dyn SandboxReceiverCustody>,
    ) -> Self {
        Self {
            store,
            custody,
            cursor: AsyncMutex::default(),
        }
    }

    pub(super) async fn run_credential_deliveries(
        &self,
        worker: &SandboxWorker,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        let port = CredentialPorts {
            receiver: self,
            worker,
            routing,
        };
        credential_delivery::run(&port, &self.cursor, scope, WORK_BATCH_SIZE).await
    }
}

struct CredentialPorts<'a> {
    receiver: &'a RegisteredCredentialReceiver,
    worker: &'a SandboxWorker,
    routing: &'a DispatchRouting,
}

#[async_trait::async_trait]
impl CredentialDeliveryPort for CredentialPorts<'_> {
    type Proof = CredentialReceiverProof;
    type Reservation<'a>
        = ClaimSlot<'a>
    where
        Self: 'a;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError> {
        self.receiver
            .store
            .due_credential_deliveries(scope, after, limit)
            .await
    }

    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool {
        placement_accepts(self.routing, candidate)
    }

    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<Self::Reservation<'a>> {
        self.worker.scoped_inflight.reserve(id)
    }

    async fn confirm(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
    ) -> Result<Option<Self::Proof>, SandboxStoreError> {
        self.receiver
            .custody
            .confirm_active_credential_receiver(scope, sandbox, epoch)
            .await
    }

    async fn maintain(
        &self,
        candidate: &ScopedCandidate<SandboxId>,
        sandbox: &Sandbox,
        proof: Self::Proof,
        member: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.worker
            .maintain_active_credential(&self.receiver.store, sandbox, proof, member, &|| {
                placement_accepts(self.routing, candidate)
            })
            .await
    }
}

#[cfg(test)]
impl SandboxWorker {
    pub(crate) fn install_credential_receiver(
        &self,
        store: Arc<MongoSandboxStore>,
        custody: Arc<dyn SandboxReceiverCustody>,
    ) -> Result<(), SandboxStoreError> {
        self.credential_receiver
            .set(RegisteredCredentialReceiver::new(store, custody))
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "Sandbox credential receiver is already registered",
                )
            })
    }
}
