verus! {

pub open spec fn worker_commit_rule<E>(outcome: Result<(), (E, bool, bool)>, result: WorkerCommit<E>) -> bool {
    match result {
        WorkerCommit::Confirmed => outcome.is_ok(),
        WorkerCommit::Lost => outcome.is_err() && outcome->Err_0.1,
        WorkerCommit::ReadBack => outcome.is_err() && !outcome->Err_0.1 && outcome->Err_0.2,
        WorkerCommit::Refused(error) => outcome == Err((error, false, false)),
    }
}

pub open spec fn worker_publication_rule<I>(id: I, committed: bool, completed: bool, result: WorkerPublication<I>) -> bool {
    &&& (!committed ==> result == WorkerPublication::Lost(id))
    &&& (committed && !completed ==> result == WorkerPublication::Acknowledge(id))
    &&& (committed && completed ==> result == WorkerPublication::PublishCompletionThenAcknowledge(id))
}

pub open spec fn final_scan_rule<C>(clean: bool, checkpoint: Option<C>, result: FinalScan<C>) -> bool {
    match result {
        FinalScan::Complete(evidence) => clean && checkpoint == Some(evidence),
        FinalScan::BlockOnResidue => !clean && checkpoint.is_none(),
        FinalScan::Invalid => clean != checkpoint.is_some(),
    }
}

pub open spec fn step_effect_rule<I, P, V, R, T, B>(
    final_step: bool,
    outcome: EffectResult<I, P, V, R, T, B>,
    plan: EffectPlan<I, P, V, R, T, B>,
) -> bool {
    match plan {
        EffectPlan::SaveInventoryThenAdvance(payload) => !final_step && outcome == EffectResult::Inventoried(payload),
        EffectPlan::ValidateFinalScan(payload) => final_step && outcome == EffectResult::Verified(payload),
        EffectPlan::SaveInventoryThenDefer(payload) => outcome == EffectResult::Progressed(payload),
        EffectPlan::SaveInventoryThenBlock(payload) => outcome == EffectResult::Refused(payload),
        EffectPlan::Retry(reason) => outcome == EffectResult::Transient(reason),
        EffectPlan::Block(reason) => outcome == EffectResult::Blocked(reason),
        EffectPlan::Invalid => (final_step && outcome is Inventoried) || (!final_step && outcome is Verified),
    }
}

pub open spec fn renewal_plan_rule<T, E>(
    committing: bool,
    outcome: Result<T, (E, bool, bool)>,
    plan: RenewalPlan<T, E>,
) -> bool {
    let lease_lost = outcome.is_err() && (outcome->Err_0.1 || committing && outcome->Err_0.2);
    match plan {
        RenewalPlan::Continue(renewed) => outcome == Ok(renewed),
        RenewalPlan::Lost => lease_lost,
        RenewalPlan::Refused(error) => outcome.is_err() && !lease_lost && outcome->Err_0.0 == error,
    }
}

pub open spec fn named_record_residue(records: Seq<(&str, u64)>) -> Seq<&str>
    decreases records.len()
{
    if records.len() == 0 {
        Seq::empty()
    } else {
        let before = named_record_residue(records.drop_last());
        if records.last().1 > 0 { before.push(records.last().0) } else { before }
    }
}

pub open spec fn residue_name_when(present: bool, name: &str) -> Seq<&str> {
    if present { seq![name] } else { Seq::empty() }
}

pub open spec fn residue_class_names_rule(
    records: Seq<(&str, u64)>,
    objects: u64,
    homes: usize,
    remaining_keys: u64,
    empty_key_observed: bool,
    names: Seq<&str>,
) -> bool {
    names =~= named_record_residue(records)
        + residue_name_when(objects != 0, "objects")
        + residue_name_when(homes != 0, "homes")
        + residue_name_when(remaining_keys != 0 || !empty_key_observed, "keys")
}


pub open spec fn worker_store_error_rule(error: AccountDeletionError, result: (AccountDeletionError, bool, bool)) -> bool {
    &&& result.0 == error
    &&& (result.1 <==> error is StaleFence || error is Conflict)
    &&& (result.2 <==> error is RecoveryRequired)
}

pub open spec fn worker_renewal_error_rule(error: AccountDeletionError, result: (AccountDeletionError, bool, bool)) -> bool {
    &&& result.0 == error
    &&& (result.1 <==> error is StaleFence)
    &&& (result.2 <==> error is Conflict)
}

pub open spec fn deletion_error_message_rule(error: AccountDeletionError, message: (&str, Option<&str>)) -> bool {
    match error {
        AccountDeletionError::Unavailable => message.0@ == "account deletion is unavailable"@ && message.1.is_none(),
        AccountDeletionError::AcknowledgementRequired => message.0@ == "irreversible deletion must be acknowledged"@ && message.1.is_none(),
        AccountDeletionError::RequiresOwnerSession => message.0@ == "account deletion requires an owner session"@ && message.1.is_none(),
        AccountDeletionError::NotFound => message.0@ == "account deletion was not found"@ && message.1.is_none(),
        AccountDeletionError::Conflict => message.0@ == "account deletion changed"@ && message.1.is_none(),
        AccountDeletionError::Invalid => message.0@ == "invalid account deletion transition"@ && message.1.is_none(),
        AccountDeletionError::InvalidIdempotencyKey => message.0@ == "invalid idempotency key"@ && message.1.is_none(),
        AccountDeletionError::StaleFence => message.0@ == "account deletion lease is stale"@ && message.1.is_none(),
        AccountDeletionError::RecoveryRequired => message.0@ == "replay the same request to reconcile its commit"@ && message.1.is_none(),
        AccountDeletionError::InProgress => message.0@ == "account deletion is in progress"@ && message.1.is_none(),
        AccountDeletionError::Store(detail) => message.0@ == "account deletion store unavailable: "@ && message.1.is_some() && message.1->Some_0@ == detail@,
    }
}

}
