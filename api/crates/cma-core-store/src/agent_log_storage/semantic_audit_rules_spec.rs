verus! {

pub open spec fn audit_checkpoint_position(
    prior: (u64, u64), current: (u64, u64), confirmed: bool,
) -> bool {
    confirmed <==> prior == current
}

pub open spec fn audit_row_selection<R>(
    fold_valid: bool, observed: Option<&R>, source: AuditRow<'_, R>,
) -> bool {
    &&& (source is Unneeded) <==> fold_valid
    &&& (source is LookUp) <==> (!fold_valid && observed is None)
    &&& (source matches AuditRow::Observed(row) ==> observed == Some(row))
}

pub open spec fn audit_prior_trusted(prior: Option<PriorCheckpoint<'_>>, current: AuditedAgent<'_>) -> bool {
    prior matches Some(prior) && prior.position == current.position
        && prior.history@ == current.history@ && prior.valid && prior.matches_agent
}

pub open spec fn audit_checkpoint_step(
    fold_valid: bool, prior: Option<PriorCheckpoint<'_>>, current: AuditedAgent<'_>,
    retained_valid: Option<bool>, step: AuditStep,
) -> bool {
    let same_checkpoint = !fold_valid && audit_prior_trusted(prior, current);
    &&& (step is Validate) <==> (same_checkpoint && retained_valid is None)
    &&& (step is Quarantine) <==> (same_checkpoint && retained_valid == Some(false))
}

}
