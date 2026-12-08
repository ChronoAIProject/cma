use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::{
    CommittedReceiverStop, ReceiverPauseLookup, ReceiverReplacement, ReceiverSettlementFailure,
};
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

use super::{
    super::{
        sandbox_transactions::atomic_retire::Seal, sandboxes::read_sandbox, MongoSandboxStore,
    },
    committed_generation, committed_replacement, replacement_lease,
};

#[async_trait::async_trait]
impl ReceiverPauseLookup for MongoSandboxStore {
    async fn committed_pause_generation(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
    ) -> Result<Option<u64>, ReceiverSettlementFailure> {
        let row = self
            .sandboxes
            .find_one(doc! {
                "_id": sandbox_id,
                "status": { "$in": ["paused", "retiring"] },
                "op_pause_receipt_sha256": { "$exists": true },
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|_| ReceiverSettlementFailure::Unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let sandbox = read_sandbox(&row).map_err(|_| ReceiverSettlementFailure::Invalid)?;
        Ok(committed_generation(&row, &sandbox, runtime))
    }

    async fn committed_receiver_replacement(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        predecessor_generation: u64,
    ) -> Result<Option<ReceiverReplacement>, ReceiverSettlementFailure> {
        let row = self
            .sandboxes
            .find_one(doc! {
                "_id": sandbox_id,
                "status": {"$in": ["active", "retiring"]},
                "record.runtime.runtime_id": runtime.as_str(),
                "$or": [
                    {"op_revive_receiver_predecessor": {"$exists": true}},
                    {"op_image_update_result": {"$exists": true}},
                ],
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|_| ReceiverSettlementFailure::Unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let sandbox = read_sandbox(&row).map_err(|_| ReceiverSettlementFailure::Invalid)?;
        Ok(replacement_lease(&row, &sandbox)
            .and_then(|lease| committed_replacement(&row, &sandbox, &lease))
            .filter(|(original, _)| {
                original.runtime_id == runtime.as_str()
                    && original.provision_generation == Some(predecessor_generation)
            })
            .map(|(_, successor)| successor))
    }

    async fn committed_receiver_stop(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        generation: u64,
    ) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
        lookup_committed_receiver_stop(self, sandbox_id, runtime, generation).await
    }
}

async fn lookup_committed_receiver_stop(
    store: &MongoSandboxStore,
    sandbox_id: &str,
    runtime: &RuntimeHandle,
    generation: u64,
) -> Result<CommittedReceiverStop, ReceiverSettlementFailure> {
    let row = store
        .sandboxes
        .find_one(doc! {
            "_id": sandbox_id,
            "$or": [
                { "status": { "$in": ["retiring", "retired"] } },
                { "status": "paused", "op_pause_receipt_sha256": { "$exists": true } },
                {
                    "status": "active",
                    "record.runtime.runtime_id": runtime.as_str(),
                    "$or": [
                        { "op_revive_receiver_predecessor": { "$exists": true } },
                        { "op_image_update_result": { "$exists": true } },
                    ],
                },
            ],
        })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|_| ReceiverSettlementFailure::Unavailable)?;
    let Some(row) = row else {
        return Ok(CommittedReceiverStop::default());
    };
    let sandbox = read_sandbox(&row).map_err(|_| ReceiverSettlementFailure::Invalid)?;
    let paused = committed_generation(&row, &sandbox, runtime) == Some(generation);
    let replacement = replacement_lease(&row, &sandbox)
        .and_then(|lease| committed_replacement(&row, &sandbox, &lease))
        .filter(|(original, _)| {
            original.runtime_id == runtime.as_str()
                && original.provision_generation == Some(generation)
        })
        .map(|(_, successor)| successor);
    let retired = committed_retirement(&row, &sandbox, runtime, generation);
    Ok(CommittedReceiverStop {
        paused,
        replacement,
        retired,
    })
}

fn committed_retirement(
    row: &Document,
    sandbox: &Sandbox,
    runtime: &RuntimeHandle,
    generation: u64,
) -> bool {
    if generation == 0
        || !matches!(
            sandbox.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        )
        || generation > sandbox.lifecycle.runtime_generation_high_water
    {
        return false;
    }
    let Some(lease) = sandbox.operation_lease() else {
        return false;
    };
    if Seal::read(row, &sandbox.id, &sandbox.owner, lease).is_err() {
        return false;
    }
    let matches_binding = |binding: &RuntimeBinding| {
        binding.runtime_id == runtime.as_str()
            && binding
                .provision_generation
                .is_some_and(|bound| generation <= bound)
    };
    if sandbox.runtime.as_ref().is_some_and(matches_binding)
        || sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .is_some_and(matches_binding)
    {
        return true;
    }
    let mut has_native_home = false;
    for home in sandbox.lifecycle.home.as_deref().into_iter().chain(
        sandbox
            .lifecycle
            .superseded_homes
            .iter()
            .map(|s| s.home.as_ref()),
    ) {
        if let Some(id) = crate::sandbox::native_retire::original_native_runtime_id(home) {
            has_native_home = true;
            if id == runtime.as_str() {
                return true;
            }
        }
    }
    sandbox.status == SandboxStatus::Retired
        && sandbox.runtime.is_none()
        && sandbox.lifecycle.suspended_runtime.is_none()
        && !has_native_home
}
