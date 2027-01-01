//! Decide which replacement receiver of an image update may take its reopened batch.

use super::image_update_permit::ImageUpdateEffect;
use crate::retained_revive_agents::rules::{paused_agent_lineage_matches, PausedAgentLineage};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_batch_rules_spec.rs");

/// Rule — Only an image update has a target, a batch and participants.
#[cfg_attr(verus_keep_ghost, verus_spec(updates => ensures updates_image_rule(kind, updates)))]
pub fn updates_image(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::UpdateSandboxImage)
}

/// Where one leg stores its batch, the launch that it follows and the field of its own deadline.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BatchSlot {
    pub field: &'static str,
    pub launch: ImageUpdateEffect,
    pub stored_deadline: Option<&'static str>,
}

/// Rule — The forward leg starts the target and the rollback the anchor. Each keeps its own batch, and only the rollback has a deadline of its own.
#[cfg_attr(verus_keep_ghost, verus_spec(slot => ensures batch_slot_rule(phase, slot)))]
pub fn batch_slot(phase: OpExecPhase) -> BatchSlot {
    match phase {
        OpExecPhase::Executing => BatchSlot {
            field: "op_image_update_target_dispatch",
            launch: ImageUpdateEffect::StartTarget,
            stored_deadline: None,
        },
        OpExecPhase::FencingRollback => BatchSlot {
            field: "op_image_update_anchor_dispatch",
            launch: ImageUpdateEffect::StartAnchor,
            stored_deadline: Some("$op_image_update_rollback.deadline_at_ms"),
        },
    }
}

/// Rule — The forward leg is open only while the row stores no step of the rollback.
#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    requires forall|field: &'static str| stored.requires((field,)), super::recovery_pause_rules::one_answer(stored),
    ensures leg_open_rule(phase, stored, open)
))]
pub fn leg_open(phase: OpExecPhase, stored: impl Fn(&'static str) -> bool) -> bool {
    if matches!(phase, OpExecPhase::FencingRollback) {
        return true;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn rollback_fields_named()
            ensures
                rollback_field("op_rollback_cause"@), rollback_field("op_image_update_rollback"@),
                rollback_field("op_image_update_anchor_dispatch"@), rollback_field("op_image_update_suspend_rollback_source"@),
                rollback_field("op_image_update_suspend_target"@), rollback_field("op_image_update_start_anchor"@),
                rollback_field("op_image_update_suspend_anchor"@),
        {
        }

        rollback_fields_named();
    }
    !stored("op_rollback_cause")
        && !stored("op_image_update_rollback")
        && !stored("op_image_update_anchor_dispatch")
        && !stored("op_image_update_suspend_rollback_source")
        && !stored("op_image_update_suspend_target")
        && !stored("op_image_update_start_anchor")
        && !stored("op_image_update_suspend_anchor")
}

/// The generation that a leg starts and the time until it may.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegTerms {
    pub generation: u64,
    pub deadline_at_ms: i64,
}

/// Rule — The forward leg keeps the terms of the operation. The rollback has only the terms that were reserved for it.
#[cfg_attr(verus_keep_ghost, verus_spec(terms =>
    requires phase is FencingRollback ==> reserved.requires(()) && one_late(reserved),
    ensures leg_terms_rule(phase, operation, reserved, terms)
))]
pub fn leg_terms<E>(
    phase: OpExecPhase,
    operation: LegTerms,
    reserved: impl FnOnce() -> Result<Option<LegTerms>, E>,
) -> Result<Option<LegTerms>, E> {
    match phase {
        OpExecPhase::Executing => Ok(Some(operation)),
        OpExecPhase::FencingRollback => reserved(),
    }
}

/// The receiver that a batch names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchReceiver<'a> {
    pub runtime_id: &'a str,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub payload_sha256: &'a str,
}

/// The receiver that the row and the operation allow.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllowedReceiver<'a> {
    pub runtime_id: &'a str,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub original_boot: Option<&'a str>,
    pub home_identity: &'a str,
}

/// Rule — A batch goes only to a new boot of the same runtime, Sandbox and Home at the generation of its leg. The boot and the payload have their exact form.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires
        exact_boot.requires((receiver.boot_id,)), one_result_of(exact_boot, receiver.boot_id),
        exact_payload.requires((receiver.payload_sha256,)), one_result_of(exact_payload, receiver.payload_sha256),
    ensures batch_receiver_rule(receiver, allowed, exact_boot, exact_payload, admitted)
))]
pub fn batch_receiver_admitted(
    receiver: &BatchReceiver<'_>,
    allowed: &AllowedReceiver<'_>,
    exact_boot: impl FnOnce(&str) -> bool,
    exact_payload: impl FnOnce(&str) -> bool,
) -> bool {
    let original = match allowed.original_boot {
        Some(boot) => boot == receiver.boot_id,
        None => false,
    };
    receiver.runtime_id == allowed.runtime_id
        && receiver.sandbox_id == allowed.sandbox_id
        && receiver.generation == allowed.generation
        && receiver.home_identity == allowed.home_identity
        && !original
        && exact_boot(receiver.boot_id)
        && exact_payload(receiver.payload_sha256)
}

/// Rule — A rollback judges the batch of the target that it follows and never reuses the target's boot. The forward leg follows none.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires phase is FencingRollback ==> target.requires(()) && one_late(target)
        && (forall|batch: &B| #[trigger] judge.requires((batch,))) && (forall|batch: &B| #[trigger] one_result_of(judge, batch))
        && (forall|batch: &B| #[trigger] same_boot.requires((batch,))) && (forall|batch: &B| #[trigger] one_result_of(same_boot, batch)),
    ensures anchor_follows_rule(phase, target, judge, same_boot, admitted)
))]
pub fn anchor_follows_target<B, E>(
    phase: OpExecPhase,
    target: impl FnOnce() -> Result<Option<B>, E>,
    judge: impl FnOnce(&B) -> Result<(), E>,
    same_boot: impl FnOnce(&B) -> bool,
) -> Result<bool, E> {
    if matches!(phase, OpExecPhase::Executing) {
        return Ok(true);
    }
    match target() {
        Err(error) => Err(error),
        Ok(None) => Ok(true),
        Ok(Some(batch)) => match judge(&batch) {
            Err(error) => Err(error),
            Ok(()) => Ok(!same_boot(&batch)),
        },
    }
}

/// What a proposed record of one leg may do.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStep {
    /// Store the first record of this leg.
    Record,
    /// Confirm the same record.
    Confirm,
    /// Refuse another record.
    Supersede,
}

/// Rule — One leg stores one record of its kind. The same record may repeat and another one never replaces it.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    requires stored matches Some(stored) ==> same.requires((stored, proposed)) && one_comparison(same, stored, proposed),
    ensures record_step_rule(stored, proposed, same, step)
))]
pub fn record_step<B>(
    stored: Option<&B>,
    proposed: &B,
    same: impl FnOnce(&B, &B) -> bool,
) -> RecordStep {
    match stored {
        None => RecordStep::Record,
        Some(stored) => {
            if same(stored, proposed) {
                RecordStep::Confirm
            } else {
                RecordStep::Supersede
            }
        }
    }
}

/// Rule — The forward leg must find its source before the deadline of the operation. A rollback finds it at any time.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures source_deadline_rule(phase, operation_deadline_at_ms, deadline)))]
pub fn source_deadline(phase: OpExecPhase, operation_deadline_at_ms: i64) -> Option<i64> {
    match phase {
        OpExecPhase::Executing => Some(operation_deadline_at_ms),
        OpExecPhase::FencingRollback => None,
    }
}

/// Rule — A rollback finds its source unlaunched unless the target was started and its launch was never closed.
#[cfg_attr(verus_keep_ghost, verus_spec(unlaunched =>
    requires forall|field: &'static str| stored.requires((field,)), super::recovery_pause_rules::one_answer(stored),
    ensures source_unlaunched_rule(phase, reserved, stored, unlaunched)
))]
pub fn source_unlaunched<L>(
    phase: OpExecPhase,
    reserved: Option<Option<&L>>,
    stored: impl Fn(&'static str) -> bool,
) -> bool {
    match (phase, reserved) {
        (OpExecPhase::Executing, _) | (OpExecPhase::FencingRollback, Some(Some(_))) => true,
        (OpExecPhase::FencingRollback, _) => {
            !stored("op_image_update_start_target") && !stored("op_image_update_target_dispatch")
        }
    }
}

/// Rule — An Agent takes part only while it is paused in this Sandbox and has no open turn and no turn timeout.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures participant_rule(lineage, turn, timeout, sandbox_id, owner, admitted)))]
pub fn participant_admitted<T, U>(
    lineage: &PausedAgentLineage<'_>,
    turn: Option<T>,
    timeout: Option<U>,
    sandbox_id: &str,
    owner: &str,
) -> bool {
    paused_agent_lineage_matches(lineage, sandbox_id, owner) && turn.is_none() && timeout.is_none()
}
