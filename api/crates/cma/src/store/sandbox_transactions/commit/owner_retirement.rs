use crate::sandbox::native_retire::RetireRequest;
use crate::store::sandbox_mongo::{record_bson, MongoSandboxStore};
use crate::store::sandbox_transactions::atomic_retire::Seal;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{doc, DateTime};
use mongodb::options::ReadConcern;

pub(super) async fn retire(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    requested_at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    let now_ms = DateTime::parse_rfc3339_str(requested_at)
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
        .timestamp_millis();
    let member =
        store
            .agent_manager_instance
            .as_deref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "owner retirement has no manager identity",
            ))?;
    let op_id = DeterministicKeyTree::ingress_scope_key(
        sandbox.owner.as_str(),
        "retire_sandbox",
        sandbox.id.as_str(),
    );
    let outcome = store
        .seal_retirement_with_wake(
            &RetireRequest {
                sandbox_id: &sandbox.id,
                owner: &sandbox.owner,
                op_id: &op_id,
                member,
                now_ms,
            },
            |_, _| store.sandbox_admitted.notify_one(),
        )
        .await?;
    let receipt = record_bson(outcome.receipt()).map_err(SandboxStoreError::Corrupt)?;
    let row = store
        .sandboxes
        .find_one(doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "status": { "$in": ["retiring", "retired"] },
            "owner_slot_released": true,
            "retirement_seal.receipt": receipt,
        })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    Seal::read_snapshot(&row).map(|(parent, _, _)| parent)
}
