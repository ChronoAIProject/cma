use cma_core_store::agent_receiver_pause::{
    retirement::{paused_generation, receiver_stop, replacement},
    ReceiverReaders, RetireSeal,
};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox};
use layer3_adapter::owner_protocol::{
    CommittedReceiverStop, ReceiverPauseLookup, ReceiverReplacement, ReceiverSettlementFailure,
};
use layer3_adapter::RuntimeHandle;
use mongodb::bson::Document;

use super::super::{
    sandbox_transactions::atomic_retire::Seal, sandboxes::read_sandbox, MongoSandboxStore,
};

pub(super) const READERS: ReceiverReaders = ReceiverReaders {
    sandbox: read_sandbox,
    seal: read_seal,
    native_runtime: crate::sandbox::native_retire::original_native_runtime_id,
};

fn read_seal(row: &Document, sandbox: &Sandbox, lease: &ActiveOpLease) -> Option<RetireSeal> {
    let seal = Seal::read(row, &sandbox.id, &sandbox.owner, lease).ok()?;
    Some(RetireSeal {
        operation: seal.receipt.op_id,
        fence: seal.receipt.op_fence,
    })
}

#[async_trait::async_trait]
impl ReceiverPauseLookup for MongoSandboxStore {
    async fn committed_pause_generation(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure> {
        paused_generation(self.core(), &READERS, sandbox_id, runtime.as_str()).await
    }

    async fn committed_receiver_replacement(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        predecessor_generation: u64,
    ) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure> {
        let runtime = runtime.as_str();
        replacement(
            self.core(),
            &READERS,
            sandbox_id,
            runtime,
            predecessor_generation,
        )
        .await
    }

    async fn committed_receiver_stop(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        generation: u64,
    ) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
        receiver_stop(
            self.core(),
            &READERS,
            sandbox_id,
            runtime.as_str(),
            generation,
        )
        .await
    }
}
