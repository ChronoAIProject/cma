use super::{sandboxes::read_sandbox, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::{ReceiverPauseLookup, ReceiverSettlementFailure};
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use sha2::{Digest, Sha256};

pub(crate) fn pause_receipt_sha256(
    runtime: &RuntimeBinding,
    home_identity: &str,
) -> Result<String, serde_json::Error> {
    let evidence = serde_json::to_vec(&(runtime, home_identity))?;
    Ok(format!("{:x}", Sha256::digest(evidence)))
}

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
}

fn committed_generation(row: &Document, sandbox: &Sandbox, runtime: &RuntimeHandle) -> Option<u64> {
    if row.get_str("op_committed_phase").ok()? != "executing" || sandbox.runtime.is_some() {
        return None;
    }
    let binding = sandbox.lifecycle.suspended_runtime.as_deref()?;
    let generation = binding
        .provision_generation
        .filter(|generation| *generation > 0)?;
    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = bson::deserialize_from_bson(row.get("op_quiescence_target")?.clone()).ok()?
    else {
        return None;
    };
    if binding.runtime_id != runtime.as_str()
        || binding.runtime_id != runtime_id
        || binding.boot_id.as_deref() != Some(boot_id.as_str())
        || row.get_str("op_pause_receipt_sha256").ok()?
            != pause_receipt_sha256(binding, &home_identity).ok()?
    {
        return None;
    }
    let lease = sandbox.operation_lease()?;
    let terminal_fence = unsigned(row.get_document("op_terminal_result").ok()?, "op_fence")?;
    match (sandbox.status, lease.op_kind, lease.phase) {
        (SandboxStatus::Paused, MajorOpKind::PauseSandbox, OpExecPhase::Executing)
            if terminal_fence == lease.op_fence =>
        {
            Some(generation)
        }
        // DELETE may seal Retire after Pause and before shutdown. The seal
        // preserves the immediate predecessor and the completed Pause receipt.
        (SandboxStatus::Retiring, MajorOpKind::RetireSandbox, _) => {
            let predecessor = row.get_document("retirement_preemption").ok()?;
            (unsigned(predecessor, "predecessor_write_fence")? == terminal_fence
                && unsigned(predecessor, "retire_fence")? == lease.originating_fence()
                && terminal_fence.checked_add(1)? == lease.originating_fence()
                && predecessor.get_str("retire_op_id").ok()? == lease.op_id
                && !predecessor.get_str("predecessor_op_id").ok()?.is_empty())
            .then_some(generation)
        }
        _ => None,
    }
}

fn unsigned(row: &Document, key: &str) -> Option<u64> {
    match row.get(key)? {
        Bson::Int64(value) => u64::try_from(*value).ok(),
        Bson::Int32(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}
