verus! {

/// The late check or read has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The check of this one value has at most one result, with its answer or its error.
#[verifier::prophetic]
pub open spec fn one_result_of<A, T, F: FnOnce(A) -> T>(check: F, value: A) -> bool {
    forall|one: T, other: T| #[trigger] check.ensures((value,), one) && #[trigger] check.ensures((value,), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

pub open spec fn updates_image_rule(kind: MajorOpKind, updates: bool) -> bool {
    updates <==> kind is UpdateSandboxImage
}

pub open spec fn batch_slot_rule(phase: OpExecPhase, slot: BatchSlot) -> bool {
    if phase is FencingRollback {
        slot.field@ == "op_image_update_anchor_dispatch"@ && slot.launch is StartAnchor
            && slot.stored_deadline is Some && slot.stored_deadline->0@ == "$op_image_update_rollback.deadline_at_ms"@
    } else {
        slot.field@ == "op_image_update_target_dispatch"@ && slot.launch is StartTarget
            && slot.stored_deadline is None
    }
}

/// Every field that only the rollback of an image update stores.
pub open spec fn rollback_field(field: Seq<char>) -> bool {
    ||| field == "op_rollback_cause"@
    ||| field == "op_image_update_rollback"@
    ||| field == "op_image_update_anchor_dispatch"@
    ||| field == "op_image_update_suspend_rollback_source"@
    ||| field == "op_image_update_suspend_target"@
    ||| field == "op_image_update_start_anchor"@
    ||| field == "op_image_update_suspend_anchor"@
}

#[verifier::prophetic]
pub open spec fn leg_open_rule<F: Fn(&'static str) -> bool>(phase: OpExecPhase, stored: F, open: bool) -> bool {
    if phase is FencingRollback {
        open
    } else if open {
        forall|name: Seq<char>| #[trigger] rollback_field(name) ==> super::recovery_pause_rules::answered(stored, name, false)
    } else {
        exists|name: Seq<char>| #[trigger] rollback_field(name) && super::recovery_pause_rules::answered(stored, name, true)
    }
}

#[verifier::prophetic]
pub open spec fn leg_terms_rule<E, F: FnOnce() -> Result<Option<LegTerms>, E>>(
    phase: OpExecPhase, operation: LegTerms, reserved: F, terms: Result<Option<LegTerms>, E>,
) -> bool {
    if phase is Executing { terms == Ok::<Option<LegTerms>, E>(Some(operation)) } else { reserved.ensures((), terms) }
}

pub open spec fn receiver_named(receiver: &BatchReceiver<'_>, allowed: &AllowedReceiver<'_>) -> bool {
    &&& receiver.runtime_id@ == allowed.runtime_id@
    &&& receiver.sandbox_id@ == allowed.sandbox_id@
    &&& receiver.generation == allowed.generation
    &&& receiver.home_identity@ == allowed.home_identity@
    &&& allowed.original_boot is None || allowed.original_boot->0@ != receiver.boot_id@
}

#[verifier::prophetic]
pub open spec fn batch_receiver_rule<B: FnOnce(&str) -> bool, D: FnOnce(&str) -> bool>(
    receiver: &BatchReceiver<'_>, allowed: &AllowedReceiver<'_>, exact_boot: B, exact_payload: D, admitted: bool,
) -> bool {
    if admitted {
        receiver_named(receiver, allowed) && exact_boot.ensures((receiver.boot_id,), true)
            && exact_payload.ensures((receiver.payload_sha256,), true)
    } else {
        !receiver_named(receiver, allowed) || exact_boot.ensures((receiver.boot_id,), false)
            || exact_payload.ensures((receiver.payload_sha256,), false)
    }
}

#[verifier::prophetic]
pub open spec fn anchor_follows_rule<
    B, E, T: FnOnce() -> Result<Option<B>, E>, J: FnOnce(&B) -> Result<(), E>, S: FnOnce(&B) -> bool,
>(phase: OpExecPhase, target: T, judge: J, same_boot: S, admitted: Result<bool, E>) -> bool {
    if phase is Executing {
        admitted == Ok::<bool, E>(true)
    } else {
        exists|row: Result<Option<B>, E>| #[trigger] target.ensures((), row) && match row {
            Err(error) => admitted == Err::<bool, E>(error),
            Ok(None) => admitted == Ok::<bool, E>(true),
            Ok(Some(batch)) => match admitted {
                Err(error) => judge.ensures((&batch,), Err(error)),
                Ok(admitted) => same_boot.ensures((&batch,), !admitted)
                    && exists|valid: Result<(), E>| #[trigger] judge.ensures((&batch,), valid) && valid is Ok,
            },
        }
    }
}

#[verifier::prophetic]
pub open spec fn record_step_rule<B, F: FnOnce(&B, &B) -> bool>(
    stored: Option<&B>, proposed: &B, same: F, step: RecordStep,
) -> bool {
    match (stored, step) {
        (None, step) => step is Record,
        (Some(stored), RecordStep::Confirm) => same.ensures((stored, proposed), true),
        (Some(stored), RecordStep::Supersede) => same.ensures((stored, proposed), false),
        (Some(_), RecordStep::Record) => false,
    }
}

pub open spec fn source_deadline_rule(phase: OpExecPhase, operation_deadline_at_ms: i64, deadline: Option<i64>) -> bool {
    deadline == (if phase is Executing { Some(operation_deadline_at_ms) } else { None })
}

#[verifier::prophetic]
pub open spec fn source_unlaunched_rule<L, F: Fn(&'static str) -> bool>(
    phase: OpExecPhase, reserved: Option<Option<&L>>, stored: F, unlaunched: bool,
) -> bool {
    let closed = reserved is Some && reserved->0 is Some;
    if phase is Executing || closed {
        unlaunched
    } else if unlaunched {
        super::recovery_pause_rules::answered(stored, "op_image_update_start_target"@, false)
            && super::recovery_pause_rules::answered(stored, "op_image_update_target_dispatch"@, false)
    } else {
        super::recovery_pause_rules::answered(stored, "op_image_update_start_target"@, true)
            || super::recovery_pause_rules::answered(stored, "op_image_update_target_dispatch"@, true)
    }
}

pub open spec fn participant_rule<T, U>(
    lineage: &PausedAgentLineage<'_>, turn: Option<T>, timeout: Option<U>, sandbox_id: &str, owner: &str, admitted: bool,
) -> bool {
    admitted <==> turn is None && timeout is None
        && lineage.sandbox_id@ == sandbox_id@ && lineage.owner@ == owner@ && lineage.status@ == "paused"@
}

} // verus!
