//! The stored proof that a Pause, a Revive, an image update or a retirement stopped one runtime.
use cma_kit_mongo::{integer::unsigned_value, signed};
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRuntimeLineage, SandboxStoreError},
    RuntimeBinding, Sandbox, SandboxHome,
};
use layer3_adapter::{owner_protocol::ReceiverReplacement, wire::v4::RuntimeIdentity};
use mongodb::bson::{self, doc, Bson, Document};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    agent_stop_evidence::rules::required_value,
    sandbox_transactions::{image_update_permits::ImageUpdateTarget, ApplyError},
    work_schema::sandbox_terminal_receipt_fence,
};

pub mod retirement;
pub mod rules;
use rules::{
    pause_before, pause_ended, pause_held, pause_holder, pause_names, pause_precedes,
    pause_recorded, pause_sealed, paused_generation, replacement_holder, replacement_kind,
    revive_failure, revive_recorded, rolled_back_generation, runtime_replaced, sealed_before,
    started_runtime, stopped_binding, update_recorded, BoundRuntime, PauseEnd, PauseHolder,
    PausedHome, ReceiptBinding, Replacement, ReplacementHolder, SealedOperation, StoppedBinding,
    StoredEnd, StoredRevive, UpdateResult, UpdateTarget,
};

/// The retirement that sealed a Sandbox.
#[derive(Clone, Debug)]
pub struct RetireSeal {
    pub operation: String,
    pub fence: u64,
}

/// Read the seal of the retirement that holds this Sandbox under this lease.
pub type ReadSeal = fn(&Document, &Sandbox, &ActiveOpLease) -> Option<RetireSeal>;

/// The decoders that the application lends to the proofs.
#[derive(Clone, Copy)]
pub struct ReceiverReaders {
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub seal: ReadSeal,
    pub native_runtime: fn(&SandboxHome) -> Option<String>,
}

/// Keep the binding that a Revive replaces beside the operation that replaces it.
// formal: core — Keep the suspended binding under the operation and the fence of this Revive. | BSON encoder | A Sandbox without one is a conflict. | agent_stop_evidence::rules::required_value
pub fn retain_revive_predecessor(
    fields: &mut Document,
    current: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<(), ApplyError> {
    let suspended = current.lifecycle.suspended_runtime.as_deref();
    let source = required_value(suspended, ApplyError::Domain(SandboxStoreError::Conflict))?;
    let corrupt = |detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail));
    let fence = signed(lease.op_fence, "Revive receiver write fence").map_err(corrupt)?;
    let binding =
        bson::serialize_to_document(source).map_err(|error| corrupt(error.to_string()))?;
    fields.insert(
        "op_revive_receiver_predecessor",
        doc! {"operation_id": &lease.op_id, "write_fence": fence, "binding": binding},
    );
    Ok(())
}

/// The digest of the receipt that a Pause of this binding leaves.
// formal: blocked — Hash the binding and its Home. | Serde JSON and SHA-256 | Both are encoded as one pair, so a change of either changes the digest. | receiver_pause::a_pause_is_proved_by_its_receipt
pub fn pause_receipt_sha256(
    runtime: &RuntimeBinding,
    home_identity: &str,
) -> Result<String, serde_json::Error> {
    let evidence = serde_json::to_vec(&(runtime, home_identity))?;
    Ok(format!("{:x}", Sha256::digest(evidence)))
}

// formal: blocked — Borrow a binding for the rules. | Layer 2 runtime binding | Each text is borrowed and the generation is copied unchanged. | receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
pub(crate) fn bound(binding: &RuntimeBinding) -> BoundRuntime<'_> {
    BoundRuntime {
        runtime: &binding.runtime_id,
        version: &binding.runtime_version,
        generation: binding.provision_generation,
        boot: binding.boot_id.as_deref(),
    }
}

// formal: blocked — Read a stored number that is not negative. | BSON integer types | Both integer widths are read, and cma_kit_mongo::integer::unsigned_value refuses a negative number. | receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
fn unsigned(row: &Document, key: &str) -> Option<u64> {
    match row.get(key)? {
        Bson::Int64(value) => unsigned_value(*value),
        Bson::Int32(value) => unsigned_value(i64::from(*value)),
        _ => None,
    }
}

// formal: blocked — Borrow the digits of a stored digest. | BSON document lookup | A missing digest and one that is no text are absent. | receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
fn digest<'a>(row: &'a Document, key: &str) -> Option<&'a [u8]> {
    row.get_str(key).ok().map(str::as_bytes)
}

// formal: blocked — Borrow the end of the last operation. | BSON document lookup | Its phase, its fence and its digest are absent when the row does not hold them. | receiver_pause::a_revive_replaces_its_runtime_only_as_it_is_recorded
fn stored_end(row: &Document) -> StoredEnd<'_> {
    let terminal = row.get_document("op_terminal_result").ok();
    StoredEnd {
        phase: row.get_str("op_committed_phase").ok(),
        fence: terminal.and_then(|terminal| unsigned(terminal, "op_fence")),
        digest: terminal.and_then(|terminal| digest(terminal, "sha256")),
    }
}

/// The runtime that a committed Revive or image update replaced, and the runtime in its place.
// formal: core — Report a replacement only for the operation that ended, and only for the running successor. | BSON and Serde decoder | The kind of the operation chooses the record that is read. An unreadable record proves nothing. Also decided by agent_receiver_pause::rules::runtime_replaced. | agent_receiver_pause::rules::replacement_kind
pub fn committed_replacement(
    row: &Document,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    let successor = sandbox.runtime.as_ref()?;
    let (original, replacement) = match replacement_kind(&lease.observe(), &stored_end(row))? {
        Replacement::Revive => revived(row, lease, sandbox, successor)?,
        Replacement::ImageUpdate => image_updated(row, lease, sandbox, successor)?,
    };
    let high_water = sandbox.lifecycle.runtime_generation_high_water;
    runtime_replaced(&bound(&original), &bound(successor), high_water)
        .then_some((original, replacement))
}

// formal: core — Name the runtime that a Revive replaced, and the one that it started. | BSON and Serde decoder | The replaced binding and the dispatch are read from their own records. Also decided by agent_receiver_pause::rules::started_runtime. | agent_receiver_pause::rules::revive_recorded
fn revived(
    row: &Document,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    successor: &RuntimeBinding,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    let predecessor = row.get_document("op_revive_receiver_predecessor").ok()?;
    let binding = predecessor.get_document("binding").ok()?;
    let original: RuntimeBinding = bson::deserialize_from_document(binding.clone()).ok()?;
    let dispatch = row.get_document("op_revive_dispatch").ok()?;
    let stored = StoredRevive {
        operation: predecessor.get_str("operation_id").ok(),
        fence: unsigned(predecessor, "write_fence"),
        version: &original.runtime_version,
        runtime: dispatch.get_str("runtime_id").ok(),
        boot: dispatch.get_str("boot_id").ok(),
        payload: digest(dispatch, "payload_sha256"),
        receipt: digest(row, "op_revive_receipt_sha256"),
    };
    if !revive_recorded(&lease.observe(), &stored, &bound(successor)) {
        return None;
    }
    let home = dispatch.get_str("home_identity").ok()?;
    let identity = running_identity(sandbox, successor, home.to_owned())?;
    Some((original, ReceiverReplacement::Revive(identity)))
}

// formal: core — Name the runtime that an image update replaced, and the one that it started. | BSON and Serde decoder, Layer 2 Home attachment | The admitted target and the result are read from their own records. Also decided by agent_receiver_pause::rules::started_runtime. | agent_receiver_pause::rules::update_recorded
fn image_updated(
    row: &Document,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    successor: &RuntimeBinding,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    let target = row.get_document("op_image_update_target").ok()?;
    let target: ImageUpdateTarget = bson::deserialize_from_document(target.clone()).ok()?;
    let result = row.get_document("op_image_update_result").ok()?;
    let admitted = UpdateTarget {
        operation: &target.operation_id,
        request: &target.request_id,
        origin: target.origin_fence,
        generation: target.generation,
        image: &target.target_image,
        original: &target.original.runtime_version,
    };
    let ended = UpdateResult {
        operation: result.get_str("operation_id").ok(),
        request: result.get_str("request_id").ok(),
        origin: unsigned(result, "origin_fence"),
        fence: unsigned(result, "write_fence"),
        generation: unsigned(result, "generation"),
        runtime: result.get_str("runtime_id").ok(),
        boot: result.get_str("boot_id").ok(),
        actual: result.get_str("actual_image").ok(),
        target: result.get_str("target_image").ok(),
        original: result.get_str("original_image").ok(),
        rollback: result.get_bool("rollback").ok(),
        receipt: digest(result, "receipt_sha256"),
    };
    if !update_recorded(&lease.observe(), &admitted, &ended, &bound(successor)) {
        return None;
    }
    let home = sandbox.lifecycle.home.as_ref()?.attachment()?;
    let identity = running_identity(sandbox, successor, home.identity().ok()?)?;
    Some((target.original, ReceiverReplacement::ImageUpdate(identity)))
}

// formal: core — Name the running start of a Sandbox on this Home. | Runtime Wire identity | The texts are copied unchanged. | agent_receiver_pause::rules::started_runtime
fn running_identity(
    sandbox: &Sandbox,
    running: &RuntimeBinding,
    home_identity: String,
) -> Option<RuntimeIdentity> {
    let (generation, boot) = started_runtime(&bound(running))?;
    Some(RuntimeIdentity {
        sandbox_id: sandbox.id.as_str().to_owned(),
        generation,
        home_identity,
        boot_id: boot.to_owned(),
    })
}

// formal: blocked — Decode the record of an operation that a retirement ended. | BSON and Serde decoder | An unreadable record proves nothing. | receiver_pause::a_retirement_keeps_the_operation_before_it
fn sealed_record<T: DeserializeOwned>(row: &Document, key: &str) -> Option<T> {
    let seal = row.get_document("retirement_seal").ok()?;
    bson::deserialize_from_document(seal.get_document(key).ok()?.clone()).ok()
}

/// The lease of the operation that may have replaced the runtime.
// formal: core — Take the lease of the Sandbox, or the one that its retirement ended. | BSON and Serde decoder | The seal is read by the application, and only for a retiring Sandbox. Also decided by agent_receiver_pause::rules::sealed_before. | agent_receiver_pause::rules::replacement_holder
fn replacement_lease(row: &Document, sandbox: &Sandbox, seal: ReadSeal) -> Option<ActiveOpLease> {
    let current = sandbox.operation_lease()?;
    match replacement_holder(sandbox.status)? {
        ReplacementHolder::Current => Some(current.clone()),
        ReplacementHolder::Sealed => {
            let seal = seal(row, sandbox, current)?;
            let proof: RetirementReplacement = sealed_record(row, "preceding_replacement")?;
            let ended = SealedOperation {
                operation: &proof.predecessor.op_id,
                fence: proof.predecessor.op_fence,
                retire_operation: &proof.retire_op_id,
                retire_fence: proof.retire_fence,
            };
            sealed_before(&ended, &seal.operation, seal.fence).then_some(proof.predecessor)
        }
    }
}

/// The replacement that a retirement ended, as its seal keeps it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementReplacement {
    pub predecessor: ActiveOpLease,
    pub retire_op_id: String,
    pub retire_fence: u64,
}

impl RetirementReplacement {
    /// Keep the committed replacement that this retirement ends.
    // formal: core — Keep a replacement only of an active Sandbox and only when it is committed. | BSON and Serde decoder | The lease is copied beside the operation and the fence of the retirement. Also decided by agent_receiver_pause::rules::replacement_kind. | agent_receiver_pause::rules::replacement_holder
    pub fn capture(row: &Document, sandbox: &Sandbox, retire: &ActiveOpLease) -> Option<Self> {
        let ReplacementHolder::Current = replacement_holder(sandbox.status)? else {
            return None;
        };
        let predecessor = sandbox.operation_lease()?;
        committed_replacement(row, sandbox, predecessor)?;
        Some(Self {
            predecessor: predecessor.clone(),
            retire_op_id: retire.op_id.clone(),
            retire_fence: retire.op_fence,
        })
    }
}

/// Read the cause only after the retained Revive published its terminal receipt
/// at the current fence. Entering rollback alone does not settle an operation.
// formal: core — Name the cause of a Revive only after its rollback ended. | BSON document lookup | The fence comes from the checked terminal receipt. | agent_receiver_pause::rules::revive_failure
pub fn committed_revive_failure(sandbox: &Sandbox, row: &Document) -> Option<(u64, &'static str)> {
    let lease = sandbox.operation_lease()?;
    let fence = sandbox_terminal_receipt_fence(row).ok()??;
    let end = StoredEnd {
        phase: row.get_str("op_committed_phase").ok(),
        fence: unsigned_value(fence),
        digest: digest(row, "op_revive_rollback_sha256"),
    };
    revive_failure(
        &lease.observe(),
        sandbox.status,
        sandbox.runtime.is_some(),
        &end,
        row.get_str("op_rollback_cause").ok(),
    )
}

/// The generation of this runtime that a committed Pause or a failed Revive left stopped.
// formal: core — Take the stopped generation from the operation that the status of the Sandbox names. | BSON and Serde decoder | A failed Revive replaced the receipt of its Pause, so its rollback names the generation whose absence the adapter still verifies. Also decided by agent_receiver_pause::rules::rolled_back_generation, agent_receiver_pause::rules::pause_held and agent_receiver_pause::rules::paused_generation. | agent_receiver_pause::rules::pause_holder
pub fn committed_generation(
    row: &Document,
    sandbox: &Sandbox,
    runtime: &str,
    seal: ReadSeal,
) -> Option<u64> {
    let lease = sandbox.operation_lease()?;
    let holder = pause_holder(sandbox.status, lease.op_kind)?;
    if let PauseHolder::FailedRevive = holder {
        let suspended = sandbox.lifecycle.suspended_runtime.as_deref()?;
        let home = sandbox.retained_home_recovery()?;
        committed_revive_failure(sandbox, row)?;
        return rolled_back_generation(
            &bound(suspended),
            runtime,
            row.get_str("runtime_image").ok(),
            home.source_generation,
            sandbox.lifecycle.runtime_generation_high_water,
        );
    }
    let (binding, terminal) = committed_pause(row, sandbox)?;
    let proved = match holder {
        PauseHolder::Current => pause_held(&lease.observe(), &lease.op_id, terminal.fence),
        PauseHolder::Sealed => sealed_pause(row, sandbox, lease, &terminal, seal),
        PauseHolder::FailedRevive => false,
    };
    if proved {
        paused_generation(&bound(binding), runtime)
    } else {
        None
    }
}

// formal: core — Accept a Pause that a retirement ended only with the end that its seal keeps. | BSON and Serde decoder | The seal is read by the application. | agent_receiver_pause::rules::pause_sealed
fn sealed_pause(
    row: &Document,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
    terminal: &PauseTerminal,
    seal: ReadSeal,
) -> bool {
    let (Some(seal), Some(kept)) = (
        seal(row, sandbox, lease),
        sealed_record::<RetirementPause>(row, "preceding_pause"),
    ) else {
        return false;
    };
    let pause = SealedOperation {
        operation: &kept.pause_op_id,
        fence: kept.terminal.fence,
        retire_operation: &kept.retire_op_id,
        retire_fence: kept.retire_fence,
    };
    let (operation, fence) = (&seal.operation, seal.fence);
    pause_sealed(
        &pause,
        &kept.terminal.end(),
        &terminal.end(),
        operation,
        fence,
    )
}

/// The binding that a committed Pause suspended, and the end of that Pause.
// formal: core — Report a Pause only with its phase, its end and the receipt of the suspended binding. | BSON and Serde decoder, SHA-256 | Only a retained runtime is a target of a Pause. The digest of the receipt is computed from the stored binding. | agent_receiver_pause::rules::pause_recorded
fn committed_pause<'a>(
    row: &Document,
    sandbox: &'a Sandbox,
) -> Option<(&'a RuntimeBinding, PauseTerminal)> {
    let binding = sandbox.lifecycle.suspended_runtime.as_deref()?;
    let target = row.get("op_quiescence_target")?.clone();
    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = bson::deserialize_from_bson(target).ok()?
    else {
        return None;
    };
    let receipt = row.get_str("op_pause_receipt_sha256").ok()?;
    let computed = pause_receipt_sha256(binding, &home_identity).ok();
    let suspended = ReceiptBinding {
        binding: bound(binding),
        receipt: computed.as_deref().map(str::as_bytes),
    };
    let end = stored_end(row);
    let running = sandbox.runtime.is_some();
    let stored = Some(receipt.as_bytes());
    if !pause_recorded(&end, running, &suspended, &runtime_id, &boot_id, stored) {
        return None;
    }
    let terminal = row.get_document("op_terminal_result").ok()?;
    Some((
        binding,
        PauseTerminal {
            fence: end.fence?,
            sha256: terminal.get_str("sha256").ok()?.to_owned(),
            receipt_sha256: receipt.to_owned(),
        },
    ))
}

/// The Pause that a retirement ended, as its seal keeps it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementPause {
    pause_op_id: String,
    terminal: PauseTerminal,
    retire_op_id: String,
    retire_fence: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseTerminal {
    fence: u64,
    sha256: String,
    receipt_sha256: String,
}

impl PauseTerminal {
    // formal: blocked — Borrow the end of a Pause for the rules. | Rust String borrow | Both digests are borrowed and the fence is copied unchanged. | receiver_pause::a_retirement_keeps_the_operation_before_it
    fn end(&self) -> PauseEnd<'_> {
        PauseEnd {
            fence: self.fence,
            digest: self.sha256.as_bytes(),
            receipt: self.receipt_sha256.as_bytes(),
        }
    }
}

/// The committed Pause that the current lease of a paused Sandbox still holds.
// formal: core — Report the Pause only while the Sandbox is paused under its lease. | BSON and Serde decoder | The Pause is read from the row before its lease is compared. Also decided by agent_receiver_pause::rules::pause_held. | agent_receiver_pause::rules::pause_holder
fn held_pause<'a>(
    row: &Document,
    sandbox: &'a Sandbox,
) -> Option<(&'a RuntimeBinding, PauseTerminal, &'a ActiveOpLease)> {
    let lease = sandbox.operation_lease()?;
    let PauseHolder::Current = pause_holder(sandbox.status, lease.op_kind)? else {
        return None;
    };
    let (binding, terminal) = committed_pause(row, sandbox)?;
    if pause_held(&lease.observe(), &lease.op_id, terminal.fence) {
        Some((binding, terminal, lease))
    } else {
        None
    }
}

impl RetirementPause {
    /// The guarded Retire seal is replacing this exact committed Pause.
    // formal: core — Keep the committed Pause that this retirement ends. | Rust String clone | The operation and the end of the Pause are copied beside those of the retirement. | agent_receiver_pause::rules::pause_held
    pub fn capture(row: &Document, sandbox: &Sandbox, retire: &ActiveOpLease) -> Option<Self> {
        let (_, terminal, pause) = held_pause(row, sandbox)?;
        Some(Self {
            pause_op_id: pause.op_id.clone(),
            terminal,
            retire_op_id: retire.op_id.clone(),
            retire_fence: retire.op_fence,
        })
    }
}

/// Capture the committed physical Pause before Revive replaces its parent lease.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevivePauseProof {
    pub runtime: AgentRuntimeLineage,
    pub operation_id: String,
    terminal: PauseTerminal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<RuntimeBinding>,
}

impl RevivePauseProof {
    /// Keep the Pause that a Revive of this Sandbox follows.
    // formal: core — Keep a held Pause only of a started runtime whose receipt names the Home of the Sandbox. | SHA-256 and Rust String clone | The digest is computed from the binding and the kept Home. Also decided by agent_receiver_pause::rules::pause_held and agent_receiver_pause::rules::pause_names. | agent_receiver_pause::rules::started_runtime
    pub fn capture(row: &Document, sandbox: &Sandbox) -> Option<Self> {
        let (binding, terminal, lease) = held_pause(row, sandbox)?;
        let home = sandbox.retained_home_recovery()?;
        let (generation, boot) = started_runtime(&bound(binding))?;
        let runtime = AgentRuntimeLineage {
            sandbox_id: sandbox.id.clone(),
            generation,
            home_identity: home.home_identity.clone(),
            boot_id: boot.to_owned(),
        };
        let proof = Self {
            runtime,
            operation_id: lease.op_id.clone(),
            terminal,
            binding: Some(binding.clone()),
        };
        proof.matches_binding(binding).then_some(proof)
    }

    /// The binding of the runtime that this Pause stopped.
    // formal: core — Name the suspended binding, or the kept one after a later start. | Layer 2 Sandbox | Both bindings are borrowed. | agent_receiver_pause::rules::stopped_binding
    pub fn stop_binding<'a>(&'a self, sandbox: &'a Sandbox) -> Option<&'a RuntimeBinding> {
        let suspended = sandbox.lifecycle.suspended_runtime.as_deref()?;
        match self.stopped(suspended)? {
            StoppedBinding::Suspended => Some(suspended),
            StoppedBinding::Kept => self.binding.as_ref(),
        }
    }

    // formal: core — Choose the stopped binding by its start and its receipt. | SHA-256 | Both digests are computed with the Home of this Pause. | agent_receiver_pause::rules::stopped_binding
    fn stopped(&self, suspended: &RuntimeBinding) -> Option<StoppedBinding> {
        let (runtime, receipt) = (&self.runtime, self.terminal.receipt_sha256.as_bytes());
        let first = self.receipt_of(suspended);
        let suspended = ReceiptBinding {
            binding: bound(suspended),
            receipt: first.as_deref().map(str::as_bytes),
        };
        let digest = self.binding.as_ref().and_then(|kept| self.receipt_of(kept));
        let kept = self.binding.as_ref().map(|kept| ReceiptBinding {
            binding: bound(kept),
            receipt: digest.as_deref().map(str::as_bytes),
        });
        stopped_binding(
            runtime.generation,
            &runtime.boot_id,
            receipt,
            &suspended,
            kept.as_ref(),
        )
    }

    // formal: blocked — Hash a binding with the Home of this Pause. | Serde JSON and SHA-256 | A binding that cannot be encoded has no digest. | receiver_pause::a_revive_follows_only_the_pause_that_it_names
    fn receipt_of(&self, binding: &RuntimeBinding) -> Option<String> {
        pause_receipt_sha256(binding, &self.runtime.home_identity).ok()
    }

    /// Report whether this Pause ended before this Revive.
    // formal: core — Compare both named operations and their fences. | Rust String borrow | Both digests are checked. | agent_receiver_pause::rules::pause_precedes
    pub fn precedes_revive(&self, operation_id: &str, fence: u64) -> bool {
        pause_precedes(
            &self.operation_id,
            &self.terminal.end(),
            operation_id,
            fence,
        )
    }

    /// Report whether the receipt of this Pause names exactly this binding.
    // formal: core — Compare the start and the receipt of this binding. | SHA-256 | The digest is computed with the Home of this Pause. | agent_receiver_pause::rules::pause_names
    fn matches_binding(&self, binding: &RuntimeBinding) -> bool {
        let digest = self.receipt_of(binding);
        let named = ReceiptBinding {
            binding: bound(binding),
            receipt: digest.as_deref().map(str::as_bytes),
        };
        let (runtime, receipt) = (&self.runtime, self.terminal.receipt_sha256.as_bytes());
        pause_names(runtime.generation, &runtime.boot_id, receipt, &named)
    }

    /// Report whether this Pause is the operation before a Revive of this Sandbox.
    // formal: core — Require the lease of this Pause, its stopped binding and the same Home. | Layer 2 Sandbox | Both identities are borrowed. Also decided by agent_receiver_pause::rules::stopped_binding. | agent_receiver_pause::rules::pause_before
    pub fn matches_predecessor(&self, lease: &ActiveOpLease, sandbox: &Sandbox) -> bool {
        let suspended = sandbox.lifecycle.suspended_runtime.as_deref();
        let stopped = match suspended {
            Some(suspended) => self.stopped(suspended),
            None => None,
        };
        let pause = PausedHome {
            sandbox: self.runtime.sandbox_id.as_str(),
            home: &self.runtime.home_identity,
        };
        let home = sandbox.retained_home_recovery();
        let home = home.map(|home| home.home_identity.as_str());
        pause_before(
            &self.terminal.end(),
            &pause,
            sandbox.id.as_str(),
            home,
            stopped,
            &lease.observe(),
            &self.operation_id,
        )
    }

    /// Report whether this Pause ended under this lease and stopped exactly this binding.
    // formal: core — Compare the operation, the fence and the phase of the lease, and the start and the receipt of the binding. | Layer 2 operation lease and SHA-256 | The digest is computed with the Home of this Pause. | agent_receiver_pause::rules::pause_ended
    pub fn ended(&self, lease: &ActiveOpLease, binding: &RuntimeBinding) -> bool {
        let digest = self.receipt_of(binding);
        let named = ReceiptBinding {
            binding: bound(binding),
            receipt: digest.as_deref().map(str::as_bytes),
        };
        pause_ended(
            &lease.observe(),
            &self.operation_id,
            self.terminal.fence,
            self.runtime.generation,
            &self.runtime.boot_id,
            self.terminal.receipt_sha256.as_bytes(),
            &named,
        )
    }
}
