//! Decisions for committing and publishing an account erasure step.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worker_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountDeletionError {
    Unavailable,
    AcknowledgementRequired,
    RequiresOwnerSession,
    NotFound,
    Conflict,
    Invalid,
    InvalidIdempotencyKey,
    StaleFence,
    RecoveryRequired,
    InProgress,
    Store(String),
}

/// The original public error message and the optional backend detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_error_message_rule(*error, result)))]
pub fn account_deletion_error_message(
    error: &AccountDeletionError,
) -> (&'static str, Option<&str>) {
    match error {
        AccountDeletionError::Unavailable => ("account deletion is unavailable", None),
        AccountDeletionError::AcknowledgementRequired => {
            ("irreversible deletion must be acknowledged", None)
        }
        AccountDeletionError::RequiresOwnerSession => {
            ("account deletion requires an owner session", None)
        }
        AccountDeletionError::NotFound => ("account deletion was not found", None),
        AccountDeletionError::Conflict => ("account deletion changed", None),
        AccountDeletionError::Invalid => ("invalid account deletion transition", None),
        AccountDeletionError::InvalidIdempotencyKey => ("invalid idempotency key", None),
        AccountDeletionError::StaleFence => ("account deletion lease is stale", None),
        AccountDeletionError::RecoveryRequired => {
            ("replay the same request to reconcile its commit", None)
        }
        AccountDeletionError::InProgress => ("account deletion is in progress", None),
        AccountDeletionError::Store(detail) => (
            "account deletion store unavailable: ",
            Some(detail.as_str()),
        ),
    }
}

/// The next action after a durable store commit attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerCommit<E> {
    Confirmed,
    Lost,
    ReadBack,
    Refused(E),
}

/// Preserve the store failure or require exact readback after an uncertain write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_commit_rule(outcome, result)))]
pub fn plan_worker_commit<E>(outcome: Result<(), (E, bool, bool)>) -> WorkerCommit<E> {
    match outcome {
        Ok(()) => WorkerCommit::Confirmed,
        Err((_, true, _)) => WorkerCommit::Lost,
        Err((_, false, true)) => WorkerCommit::ReadBack,
        Err((error, false, false)) => WorkerCommit::Refused(error),
    }
}

/// The identity and ordered notification action for an observed commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerPublication<I> {
    Lost(I),
    Acknowledge(I),
    PublishCompletionThenAcknowledge(I),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_publication_rule(id, committed, completed, result)))]
pub fn plan_worker_publication<I>(id: I, committed: bool, completed: bool) -> WorkerPublication<I> {
    if !committed {
        WorkerPublication::Lost(id)
    } else if completed {
        WorkerPublication::PublishCompletionThenAcknowledge(id)
    } else {
        WorkerPublication::Acknowledge(id)
    }
}

/// A final scan may complete with evidence, record residue, or refuse contradictory input.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FinalScan<C> {
    Complete(C),
    BlockOnResidue,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures final_scan_rule(clean, checkpoint, result)))]
pub fn plan_final_scan<C>(clean: bool, checkpoint: Option<C>) -> FinalScan<C> {
    match (clean, checkpoint) {
        (true, Some(evidence)) => FinalScan::Complete(evidence),
        (false, None) => FinalScan::BlockOnResidue,
        (true, None) | (false, Some(_)) => FinalScan::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EffectResult<I, P, V, R, T, B> {
    Inventoried(I),
    Progressed(P),
    Verified(V),
    Refused(R),
    Transient(T),
    Blocked(B),
}

/// Action names describe the order of inventory and transition writes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EffectPlan<I, P, V, R, T, B> {
    SaveInventoryThenAdvance(I),
    SaveInventoryThenDefer(P),
    ValidateFinalScan(V),
    SaveInventoryThenBlock(R),
    Retry(T),
    Block(B),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures step_effect_rule(final_step, outcome, result)))]
pub fn plan_step_effect<I, P, V, R, T, B>(
    final_step: bool,
    outcome: EffectResult<I, P, V, R, T, B>,
) -> EffectPlan<I, P, V, R, T, B> {
    match outcome {
        EffectResult::Inventoried(payload) if !final_step => {
            EffectPlan::SaveInventoryThenAdvance(payload)
        }
        EffectResult::Progressed(payload) => EffectPlan::SaveInventoryThenDefer(payload),
        EffectResult::Verified(payload) if final_step => EffectPlan::ValidateFinalScan(payload),
        EffectResult::Refused(payload) => EffectPlan::SaveInventoryThenBlock(payload),
        EffectResult::Transient(reason) => EffectPlan::Retry(reason),
        EffectResult::Blocked(reason) => EffectPlan::Block(reason),
        EffectResult::Inventoried(_) | EffectResult::Verified(_) => EffectPlan::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RenewalPlan<T, E> {
    Continue(T),
    Lost,
    Refused(E),
}

/// Use the renewed state only after success. A stale local lease or a conflicting renewal commit abandons the claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_plan_rule(committing, outcome, result)))]
pub fn plan_renewal<T, E>(
    committing: bool,
    outcome: Result<T, (E, bool, bool)>,
) -> RenewalPlan<T, E> {
    match outcome {
        Ok(renewed) => RenewalPlan::Continue(renewed),
        Err((_, true, _)) => RenewalPlan::Lost,
        Err((_, false, true)) if committing => RenewalPlan::Lost,
        Err((error, _, _)) => RenewalPlan::Refused(error),
    }
}

/// List observed residue in record order, followed by the fixed object, home and key classes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures residue_class_names_rule(
    records@, objects, homes, remaining_keys, empty_key_observed, result@
)))]
pub fn residue_class_names<'a>(
    records: &[(&'a str, u64)],
    objects: u64,
    homes: usize,
    remaining_keys: u64,
    empty_key_observed: bool,
) -> Vec<&'a str> {
    let mut classes = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(),
            classes@ =~= named_record_residue(records@.take(index as int)),
        decreases records.len() - index
    ))]
    while index < records.len() {
        let (name, count) = records[index];
        if count > 0 {
            classes.push(name);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = records@.take(index as int + 1);
            assert(prefix.drop_last() =~= records@.take(index as int));
            assert(prefix.last() == (name, count));
            reveal_with_fuel(named_record_residue, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(records@.take(index as int) =~= records@);
        assert(classes@ =~= named_record_residue(records@));
    }
    if objects > 0 {
        classes.push("objects");
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(classes@ =~= named_record_residue(records@) + residue_name_when(objects != 0, "objects"));
    }
    if homes > 0 {
        classes.push("homes");
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(classes@ =~= named_record_residue(records@) + residue_name_when(objects != 0, "objects")
            + residue_name_when(homes != 0, "homes"));
    }
    if remaining_keys > 0 || !empty_key_observed {
        classes.push("keys");
    }
    classes
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_store_error_rule(error, result)))]
pub fn worker_store_error(error: AccountDeletionError) -> (AccountDeletionError, bool, bool) {
    let lost = matches!(
        error,
        AccountDeletionError::StaleFence | AccountDeletionError::Conflict
    );
    let uncertain = matches!(error, AccountDeletionError::RecoveryRequired);
    (error, lost, uncertain)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_renewal_error_rule(error, result)))]
pub fn worker_renewal_error(error: AccountDeletionError) -> (AccountDeletionError, bool, bool) {
    let stale = matches!(error, AccountDeletionError::StaleFence);
    let conflict = matches!(error, AccountDeletionError::Conflict);
    (error, stale, conflict)
}
