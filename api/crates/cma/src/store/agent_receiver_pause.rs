use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
use cma_core_store::retained_pause_custody::{
    historical_pause_custody, pause_binding_custody, HistoricalPause, PauseBinding, PauseCustody,
    PauseEvidence, PauseReceipt,
};
use cma_operation_runner::workspace::displacement::WorkspaceRuntimePin;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::ReceiverReplacement;
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, doc, Bson, Document};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[path = "agent_receiver_pause/retirement.rs"]
mod retirement;

#[cfg(test)]
#[path = "agent_receiver_replacement_tests.rs"]
mod replacement_tests;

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

pub(super) fn committed_replacement(
    row: &Document,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    let terminal = row.get_document("op_terminal_result").ok()?;
    if lease.phase != OpExecPhase::Executing
        || row.get_str("op_committed_phase").ok()? != "executing"
        || unsigned(terminal, "op_fence")? != lease.op_fence
        || !valid_digest(terminal.get_str("sha256").ok()?)
    {
        return None;
    }
    let successor = sandbox.runtime.as_ref()?;
    let successor_generation = successor.provision_generation?;
    let (original, replacement) = match lease.op_kind {
        MajorOpKind::ReviveSandbox => qualified_revive(row, lease, sandbox, successor)?,
        MajorOpKind::UpdateSandboxImage => qualified_image_update(row, lease, sandbox, successor)?,
        _ => return None,
    };
    let predecessor_generation = original.provision_generation?;
    let original_boot = original
        .boot_id
        .as_deref()
        .filter(|boot| !boot.is_empty())?;
    let successor_boot = successor
        .boot_id
        .as_deref()
        .filter(|boot| !boot.is_empty())?;
    (predecessor_generation > 0
        && successor.runtime_id == original.runtime_id
        && successor_boot != original_boot
        && successor_generation > predecessor_generation
        && successor_generation == sandbox.lifecycle.runtime_generation_high_water)
        .then_some((original, replacement))
}

fn qualified_revive(
    row: &Document,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    successor: &RuntimeBinding,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    let predecessor = row.get_document("op_revive_receiver_predecessor").ok()?;
    let original: RuntimeBinding =
        bson::deserialize_from_document(predecessor.get_document("binding").ok()?.clone()).ok()?;
    let dispatch = row.get_document("op_revive_dispatch").ok()?;
    if predecessor.get_str("operation_id").ok()? != lease.op_id
        || unsigned(predecessor, "write_fence")? != lease.op_fence
        || successor.runtime_version != original.runtime_version
        || dispatch.get_str("runtime_id").ok()? != successor.runtime_id
        || Some(dispatch.get_str("boot_id").ok()?) != successor.boot_id.as_deref()
        || !valid_digest(row.get_str("op_revive_receipt_sha256").ok()?)
        || !valid_digest(dispatch.get_str("payload_sha256").ok()?)
    {
        return None;
    }
    let identity = RuntimeIdentity {
        sandbox_id: sandbox.id.as_str().to_owned(),
        generation: successor.provision_generation?,
        home_identity: dispatch.get_str("home_identity").ok()?.to_owned(),
        boot_id: successor.boot_id.clone()?,
    };
    Some((original, ReceiverReplacement::Revive(identity)))
}

fn qualified_image_update(
    row: &Document,
    lease: &ActiveOpLease,
    sandbox: &Sandbox,
    successor: &RuntimeBinding,
) -> Option<(RuntimeBinding, ReceiverReplacement)> {
    use super::sandbox_transactions::atomic_update::ImageUpdateTarget;

    let target: ImageUpdateTarget =
        bson::deserialize_from_document(row.get_document("op_image_update_target").ok()?.clone())
            .ok()?;
    let result = row.get_document("op_image_update_result").ok()?;
    let generation = successor.provision_generation?;
    let boot_id = successor.boot_id.as_ref()?;
    if target.operation_id != lease.op_id
        || target.origin_fence != lease.originating_fence()
        || target.generation != generation
        || target.target_image != successor.runtime_version
        || result.get_str("operation_id").ok()? != lease.op_id
        || result.get_str("request_id").ok()? != target.request_id
        || unsigned(result, "origin_fence")? != target.origin_fence
        || unsigned(result, "write_fence")? != lease.op_fence
        || unsigned(result, "generation")? != generation
        || result.get_str("runtime_id").ok()? != successor.runtime_id
        || result.get_str("boot_id").ok()? != boot_id
        || result.get_str("actual_image").ok()? != successor.runtime_version
        || result.get_str("target_image").ok()? != target.target_image
        || result.get_str("original_image").ok()? != target.original.runtime_version
        || result.get_bool("rollback").ok()?
        || !valid_digest(result.get_str("receipt_sha256").ok()?)
    {
        return None;
    }
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()?;
    let identity = RuntimeIdentity {
        sandbox_id: sandbox.id.as_str().to_owned(),
        generation,
        home_identity,
        boot_id: boot_id.clone(),
    };
    Some((target.original, ReceiverReplacement::ImageUpdate(identity)))
}

fn replacement_lease(row: &Document, sandbox: &Sandbox) -> Option<ActiveOpLease> {
    let current = sandbox.operation_lease()?;
    match sandbox.status {
        SandboxStatus::Active => Some(current.clone()),
        SandboxStatus::Retiring => {
            let seal = super::sandbox_transactions::atomic_retire::Seal::read(
                row,
                &sandbox.id,
                &sandbox.owner,
                current,
            )
            .ok()?;
            let proof: RetirementReplacement = bson::deserialize_from_document(
                row.get_document("retirement_seal")
                    .ok()?
                    .get_document("preceding_replacement")
                    .ok()?
                    .clone(),
            )
            .ok()?;
            (proof.retire_op_id == seal.receipt.op_id
                && proof.retire_fence == seal.receipt.op_fence
                && proof.predecessor.op_id != seal.receipt.op_id
                && proof.predecessor.op_fence < proof.retire_fence)
                .then_some(proof.predecessor)
        }
        _ => None,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetirementReplacement {
    predecessor: ActiveOpLease,
    retire_op_id: String,
    retire_fence: u64,
}

impl RetirementReplacement {
    pub(super) fn capture(
        row: &Document,
        sandbox: &Sandbox,
        retire: &ActiveOpLease,
    ) -> Option<Self> {
        if sandbox.status != SandboxStatus::Active {
            return None;
        }
        let predecessor = sandbox.operation_lease()?;
        committed_replacement(row, sandbox, predecessor)?;
        Some(Self {
            predecessor: predecessor.clone(),
            retire_op_id: retire.op_id.clone(),
            retire_fence: retire.op_fence,
        })
    }
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Read the cause only after the retained Revive published its terminal receipt
/// at the current fence. Entering rollback alone does not settle an operation.
pub(super) fn committed_revive_failure(
    sandbox: &Sandbox,
    row: &Document,
) -> Option<(u64, &'static str)> {
    let lease = sandbox.operation_lease()?;
    if sandbox.status != SandboxStatus::Paused
        || sandbox.runtime.is_some()
        || lease.op_kind != MajorOpKind::ReviveSandbox
        || lease.phase != OpExecPhase::FencingRollback
        || row.get_str("op_committed_phase").ok()? != "fencing_rollback"
        || u64::try_from(super::work_schema::sandbox_terminal_receipt_fence(row).ok()??).ok()?
            != lease.op_fence
        || !valid_digest(row.get_str("op_revive_rollback_sha256").ok()?)
    {
        return None;
    }
    let code = match row.get_str("op_rollback_cause").ok()? {
        "deadline" => "sandbox_revive_timeout",
        "effect_refused" => "runtime_unavailable",
        _ => return None,
    };
    Some((lease.op_fence, code))
}

fn committed_generation(row: &Document, sandbox: &Sandbox, runtime: &RuntimeHandle) -> Option<u64> {
    let lease = sandbox.operation_lease()?;
    if sandbox.status == SandboxStatus::Paused && lease.op_kind == MajorOpKind::ReviveSandbox {
        // Revive replaces the Pause receipt. Its terminal rollback records the
        // generation whose physical absence the adapter must still verify.
        let binding = sandbox.lifecycle.suspended_runtime.as_deref()?;
        let generation = binding.provision_generation?;
        let home = sandbox.retained_home_recovery()?;
        committed_revive_failure(sandbox, row)?;
        return (binding.runtime_id == runtime.as_str()
            && binding.runtime_version == row.get_str("runtime_image").ok()?
            && generation > 0
            && generation == home.source_generation
            && generation <= sandbox.lifecycle.runtime_generation_high_water)
            .then_some(generation);
    }
    let (binding, terminal) = committed_pause(row, sandbox)?;
    if binding.runtime_id != runtime.as_str() {
        return None;
    }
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseTerminal {
    fence: u64,
    sha256: String,
    receipt_sha256: String,
}

/// Capture the committed physical Pause before Revive replaces its parent lease.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RevivePauseProof {
    pub(super) runtime: layer2_core::sandbox::store::AgentRuntimeLineage,
    pub(super) operation_id: String,
    terminal: PauseTerminal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<RuntimeBinding>,
}

impl RevivePauseProof {
    pub(super) fn capture(row: &Document, sandbox: &Sandbox) -> Option<Self> {
        if sandbox.status != SandboxStatus::Paused {
            return None;
        }
        let (binding, terminal) = committed_pause(row, sandbox)?;
        let lease = sandbox.operation_lease()?;
        terminal.match_pause_lease(lease)?;
        let home = sandbox.retained_home_recovery()?;
        if pause_receipt_sha256(binding, &home.home_identity).ok()? != terminal.receipt_sha256 {
            return None;
        }
        Some(Self {
            runtime: layer2_core::sandbox::store::AgentRuntimeLineage {
                sandbox_id: sandbox.id.clone(),
                generation: binding
                    .provision_generation
                    .filter(|generation| *generation > 0)?,
                home_identity: home.home_identity.clone(),
                boot_id: binding.boot_id.clone().filter(|boot| !boot.is_empty())?,
            },
            operation_id: lease.op_id.clone(),
            terminal,
            binding: Some(binding.clone()),
        })
    }

    pub(super) fn stop_binding<'a>(&'a self, sandbox: &'a Sandbox) -> Option<&'a RuntimeBinding> {
        self.matched_binding(sandbox)
    }

    // formal: blocked — Return the recorded binding only after the checked terminal and receipt gates. | RuntimeBinding and receipt serialization | Forward the original optional binding in recorded Stop mode to checked_pause_binding. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::recorded_pause_for_another_boot_cannot_settle_the_workspace
    pub(super) fn recorded_stop_binding(&self) -> Option<&RuntimeBinding> {
        self.checked_pause_binding(self.binding.as_ref(), true)
    }

    // formal: blocked — Forward the chronology-only result of historical_pause_custody. | Persisted Pause carrier and cross-crate proof | Pass the exact stored Pause and the caller's Revive operation and fence without requesting a receipt. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::legacy_initialization_uses_the_pause_retained_by_revive
    pub(super) fn precedes_revive(&self, operation_id: &str, fence: u64) -> bool {
        historical_pause_custody(
            self.pause_evidence(),
            (operation_id, fence),
            None,
            PauseReceipt::Unread,
        ) == PauseCustody::Accepted
    }

    // formal: blocked — Ask the checked binding rule to qualify the supplied Runtime receipt. | RuntimeBinding and receipt serialization | Forward the supplied binding to checked_pause_binding without applying the recorded Stop gate. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::legacy_initialization_uses_the_pause_retained_by_revive
    pub(super) fn matches_binding(&self, binding: &RuntimeBinding) -> bool {
        self.checked_pause_binding(Some(binding), false).is_some()
    }

    // formal: no decision — Borrow the original persisted Pause fields for the custody rules.
    fn pause_evidence(&self) -> PauseEvidence<'_> {
        PauseEvidence {
            operation: &self.operation_id,
            fence: self.terminal.fence,
            terminal_digest: &self.terminal.sha256,
            receipt_digest: &self.terminal.receipt_sha256,
            generation: self.runtime.generation,
            boot: &self.runtime.boot_id,
        }
    }

    // formal: blocked — Serialize and digest only the binding requested by the checked Pause gate. | RuntimeBinding and receipt serialization | Only ReadReceipt reaches the original digest effect, and only Accepted returns the same binding. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::recorded_pause_for_another_boot_cannot_settle_the_workspace
    fn checked_pause_binding<'a>(
        &self,
        binding: Option<&'a RuntimeBinding>,
        recorded_stop: bool,
    ) -> Option<&'a RuntimeBinding> {
        let pause = self.pause_evidence();
        let fields = binding.map(pause_binding_fields);
        if pause_binding_custody(pause, fields, recorded_stop, PauseReceipt::Unread)
            != PauseCustody::ReadReceipt
        {
            return None;
        }
        let binding = binding?;
        let receipt = pause_receipt_sha256(binding, &self.runtime.home_identity).ok();
        (pause_binding_custody(
            pause,
            fields,
            recorded_stop,
            PauseReceipt::Observed(receipt.as_deref()),
        ) == PauseCustody::Accepted)
            .then_some(binding)
    }

    // formal: blocked — Read the original binding receipt only after the historical rule requests it. | RuntimeBinding and receipt serialization | Supply the observed digest and unchanged prior lease, Workspace pin and successor Home to the same rule. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::legacy_initialization_uses_the_pause_retained_by_revive
    pub(super) fn settles_historical_workspace(
        &self,
        previous: &ActiveOpLease,
        original: &RuntimeBinding,
        pinned: WorkspaceRuntimePin<'_>,
        paused: WorkspaceRuntimePin<'_>,
        successor_home: &str,
        revive: &ActiveOpLease,
    ) -> bool {
        let pause = self.pause_evidence();
        let history = Some(HistoricalPause {
            previous: (
                previous.op_kind,
                previous.phase,
                &previous.op_id,
                previous.op_fence,
            ),
            original: pause_binding_fields(original),
            pinned,
            paused,
            successor_home,
        });
        let revive = (revive.op_id.as_str(), revive.originating_fence());
        if historical_pause_custody(pause, revive, history, PauseReceipt::Unread)
            != PauseCustody::ReadReceipt
        {
            return false;
        }
        let receipt = pause_receipt_sha256(original, &self.runtime.home_identity).ok();
        historical_pause_custody(
            pause,
            revive,
            history,
            PauseReceipt::Observed(receipt.as_deref()),
        ) == PauseCustody::Accepted
    }

    fn matched_binding<'a>(&'a self, sandbox: &'a Sandbox) -> Option<&'a RuntimeBinding> {
        let suspended = sandbox.lifecycle.suspended_runtime.as_deref()?;
        if self.matches_binding(suspended) {
            return Some(suspended);
        }
        suspended
            .provision_generation
            .is_some_and(|g| g > self.runtime.generation)
            .then(|| {
                self.binding
                    .as_ref()
                    .filter(|o| o.runtime_id == suspended.runtime_id && self.matches_binding(o))
            })
            .flatten()
    }

    pub(super) fn matches_predecessor(&self, lease: &ActiveOpLease, sandbox: &Sandbox) -> bool {
        self.matches_pause_lease(lease)
            && valid_digest(&self.terminal.sha256)
            && self.runtime.sandbox_id == sandbox.id
            && self.matched_binding(sandbox).is_some()
            && sandbox
                .retained_home_recovery()
                .is_some_and(|home| home.home_identity == self.runtime.home_identity)
    }

    pub(super) fn matches_pause_lease(&self, lease: &ActiveOpLease) -> bool {
        self.operation_id == lease.op_id && self.terminal.match_pause_lease(lease).is_some()
    }
}

// formal: no decision — Borrow the stored generation and boot for the checked Pause rules.
fn pause_binding_fields(binding: &RuntimeBinding) -> PauseBinding<'_> {
    PauseBinding {
        generation: binding.provision_generation,
        boot: binding.boot_id.as_deref(),
    }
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
