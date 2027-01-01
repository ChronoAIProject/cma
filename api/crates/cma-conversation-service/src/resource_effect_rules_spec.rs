verus! {

pub open spec fn retained_effect_terminal_rule(outcome: ProviderOutcome, result: bool) -> bool {
    result <==> outcome is CommitConfirmed || outcome is Rejected
}

pub open spec fn effect_page_size_rule(limit: u32, count: usize, result: bool) -> bool {
    result <==> 1 <= count as nat <= limit as nat
}

pub open spec fn effect_ledger_position_rule(after: u32, ordinal: u64, result: bool) -> bool {
    ordinal as nat == after as nat + 1 <==> result
}

pub open spec fn effect_observation_plan_rule(
    expected: EffectIntent<'_>, observed: EffectIntent<'_>, status: ProviderOutcome, current_digest: &str,
    retained: Option<(ProviderOutcome, &str)>, observations: usize, limit: usize,
    result: EffectObservationPlan,
) -> bool {
    let intent_matches = crate::effect_intent_identity::same_effect_intent_rule(expected, observed, true);
    let observable = status is Submitted || status is CommitConfirmed || status is Rejected || status is ReconciliationRequired;
    let identical = retained matches Some((previous, digest)) && previous == status && digest@ == current_digest@;
    let terminal = retained_effect_terminal_rule(status, true);
    let reserve_reached = observations as nat + 1 >= limit as nat;
    match result {
        EffectObservationPlan::EvidenceMismatch => !intent_matches || !observable,
        EffectObservationPlan::Duplicate => intent_matches && observable && identical,
        EffectObservationPlan::Capacity => intent_matches && observable && !identical && !terminal && reserve_reached,
        EffectObservationPlan::Append { terminal: recorded } => intent_matches && observable && !identical
            && terminal == recorded && (terminal || !reserve_reached),
    }
}

pub open spec fn effect_completion_rule<E>(observed: Result<bool, E>, result: EffectCompletion<E>) -> bool {
    match result {
        EffectCompletion::Terminal => observed == Ok(true),
        EffectCompletion::Unresolved => observed == Ok(false),
        EffectCompletion::Failed(error) => observed == Err(error),
    }
}

pub open spec fn effect_ledger_capture_rule<Ticket>(
    wanted: &str, actual: &str, permit: Option<Option<Ticket>>, result: EffectCapture<Ticket>,
) -> bool {
    let same = wanted@ == actual@;
    match result {
        EffectCapture::EvidenceMismatch => !same || permit == Some(None),
        EffectCapture::ObservePermit => same && permit is None,
        EffectCapture::Use(ticket) => same && permit == Some(Some(ticket)),
    }
}

pub open spec fn effect_ledger_step_rule(
    after: u32, ordinal: u64, seen: Seq<String>, id: &str, admitted: bool,
) -> bool {
    let fresh = forall |i: int| 0 <= i < seen.len() ==> (#[trigger] seen[i])@ != id@;
    admitted <==> effect_ledger_position_rule(after, ordinal, true) && fresh
}

}
