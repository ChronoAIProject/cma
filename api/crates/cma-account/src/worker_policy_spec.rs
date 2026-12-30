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


}
