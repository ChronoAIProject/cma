use super::{sandboxes::read_sandbox, MongoSandboxStore};
use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::{ReceiverPauseLookup, ReceiverSettlementFailure};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) fn retain_revive_predecessor(
    fields: &mut Document,
    current: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<(), super::sandbox_transactions::ApplyError> {
    use super::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::store::SandboxStoreError;

    let source = current
        .lifecycle
        .suspended_runtime
        .as_deref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let corrupt = |detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail));
    fields.insert("op_revive_receiver_predecessor", doc! {
        "operation_id": &lease.op_id,
        "write_fence": super::sandbox_mongo::signed(lease.op_fence, "Revive receiver write fence").map_err(corrupt)?,
        "binding": bson::serialize_to_document(source).map_err(|error| corrupt(error.to_string()))?,
    });
    Ok(())
}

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

    async fn committed_revive_successor(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        predecessor_generation: u64,
    ) -> Result<Option<RuntimeIdentity>, ReceiverSettlementFailure> {
        let row = self
            .sandboxes
            .find_one(doc! {
                "_id": sandbox_id,
                "status": "active",
                "op_revive_receiver_predecessor.binding.runtime_id": runtime.as_str(),
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|_| ReceiverSettlementFailure::Unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let sandbox = read_sandbox(&row).map_err(|_| ReceiverSettlementFailure::Invalid)?;
        Ok(committed_revive_generation(
            &row,
            &sandbox,
            runtime,
            predecessor_generation,
        ))
    }
}

fn committed_revive_generation(
    row: &Document,
    sandbox: &Sandbox,
    runtime: &RuntimeHandle,
    predecessor_generation: u64,
) -> Option<RuntimeIdentity> {
    let lease = sandbox.operation_lease()?;
    let predecessor = row.get_document("op_revive_receiver_predecessor").ok()?;
    let terminal = row.get_document("op_terminal_result").ok()?;
    if sandbox.status != SandboxStatus::Active
        || lease.op_kind != MajorOpKind::ReviveSandbox
        || lease.phase != OpExecPhase::Executing
        || row.get_str("op_committed_phase").ok()? != "executing"
        || predecessor.get_str("operation_id").ok()? != lease.op_id
        || unsigned(predecessor, "write_fence")? != lease.op_fence
        || unsigned(terminal, "op_fence")? != lease.op_fence
        || !valid_digest(terminal.get_str("sha256").ok()?)
        || !valid_digest(row.get_str("op_revive_receipt_sha256").ok()?)
    {
        return None;
    }
    let original: RuntimeBinding =
        bson::deserialize_from_document(predecessor.get_document("binding").ok()?.clone()).ok()?;
    let successor = sandbox.runtime.as_ref()?;
    let successor_generation = successor.provision_generation?;
    let dispatch = row.get_document("op_revive_dispatch").ok()?;
    let original_boot = original
        .boot_id
        .as_deref()
        .filter(|boot| !boot.is_empty())?;
    let successor_boot = successor
        .boot_id
        .as_deref()
        .filter(|boot| !boot.is_empty())?;
    let home_identity = dispatch.get_str("home_identity").ok()?;
    let valid = original.runtime_id == runtime.as_str()
        && original.provision_generation == Some(predecessor_generation)
        && predecessor_generation > 0
        && successor.runtime_id == original.runtime_id
        && successor.runtime_version == original.runtime_version
        && successor_boot != original_boot
        && successor_generation > predecessor_generation
        && successor_generation == sandbox.lifecycle.runtime_generation_high_water
        && dispatch.get_str("runtime_id").ok()? == successor.runtime_id
        && dispatch.get_str("boot_id").ok()? == successor_boot
        && valid_digest(dispatch.get_str("payload_sha256").ok()?);
    valid.then(|| RuntimeIdentity {
        sandbox_id: sandbox.id.as_str().to_owned(),
        generation: successor_generation,
        home_identity: home_identity.to_owned(),
        boot_id: successor_boot.to_owned(),
    })
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn committed_generation(row: &Document, sandbox: &Sandbox, runtime: &RuntimeHandle) -> Option<u64> {
    let (binding, terminal) = committed_pause(row, sandbox)?;
    if binding.runtime_id != runtime.as_str() {
        return None;
    }
    let lease = sandbox.operation_lease()?;
    match sandbox.status {
        SandboxStatus::Paused => terminal.match_pause_lease(lease)?,
        SandboxStatus::Retiring => {
            let seal = super::sandbox_transactions::atomic_retire::Seal::read(
                row,
                &sandbox.id,
                &sandbox.owner,
                lease,
            )
            .ok()?;
            let pause: RetirementPause = bson::deserialize_from_document(
                row.get_document("retirement_seal")
                    .ok()?
                    .get_document("preceding_pause")
                    .ok()?
                    .clone(),
            )
            .ok()?;
            if pause.retire_op_id != seal.receipt.op_id
                || pause.retire_fence != seal.receipt.op_fence
                || pause.pause_op_id.is_empty()
                || pause.pause_op_id == pause.retire_op_id
                || pause.terminal != terminal
                || terminal.fence >= pause.retire_fence
            {
                return None;
            }
        }
        _ => return None,
    }
    binding
        .provision_generation
        .filter(|generation| *generation > 0)
}

fn committed_pause<'a>(
    row: &Document,
    sandbox: &'a Sandbox,
) -> Option<(&'a RuntimeBinding, PauseTerminal)> {
    if row.get_str("op_committed_phase").ok()? != "executing" || sandbox.runtime.is_some() {
        return None;
    }
    let binding = sandbox.lifecycle.suspended_runtime.as_deref()?;
    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = bson::deserialize_from_bson(row.get("op_quiescence_target")?.clone()).ok()?
    else {
        return None;
    };
    let receipt_sha256 = row.get_str("op_pause_receipt_sha256").ok()?;
    if binding.runtime_id != runtime_id
        || binding.boot_id.as_deref() != Some(boot_id.as_str())
        || receipt_sha256 != pause_receipt_sha256(binding, &home_identity).ok()?
    {
        return None;
    }
    let terminal = row.get_document("op_terminal_result").ok()?;
    let terminal_sha256 = terminal.get_str("sha256").ok()?;
    if !valid_digest(terminal_sha256) {
        return None;
    }
    Some((
        binding,
        PauseTerminal {
            fence: unsigned(terminal, "op_fence")?,
            sha256: terminal_sha256.to_owned(),
            receipt_sha256: receipt_sha256.to_owned(),
        },
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetirementPause {
    pause_op_id: String,
    terminal: PauseTerminal,
    retire_op_id: String,
    retire_fence: u64,
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseTerminal {
    fence: u64,
    sha256: String,
    receipt_sha256: String,
}

impl PauseTerminal {
    fn match_pause_lease(&self, lease: &ActiveOpLease) -> Option<()> {
        (lease.op_kind == MajorOpKind::PauseSandbox
            && lease.phase == OpExecPhase::Executing
            && lease.op_fence == self.fence
            && !lease.op_id.is_empty())
        .then_some(())
    }
}

impl RetirementPause {
    /// The guarded Retire seal is replacing this exact committed Pause.
    pub(super) fn capture(
        row: &Document,
        sandbox: &Sandbox,
        retire: &ActiveOpLease,
    ) -> Option<Self> {
        if sandbox.status != SandboxStatus::Paused {
            return None;
        }
        let (_, terminal) = committed_pause(row, sandbox)?;
        let pause = sandbox.operation_lease()?;
        terminal.match_pause_lease(pause)?;
        Some(Self {
            pause_op_id: pause.op_id.clone(),
            terminal,
            retire_op_id: retire.op_id.clone(),
            retire_fence: retire.op_fence,
        })
    }
}

fn unsigned(row: &Document, key: &str) -> Option<u64> {
    match row.get(key)? {
        Bson::Int64(value) => u64::try_from(*value).ok(),
        Bson::Int32(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}
