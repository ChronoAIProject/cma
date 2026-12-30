verus! {

pub open spec fn evaluation_changed_rule(evaluation: &Evaluation, result: bool) -> bool {
    result <==> evaluation.entered@.len() + evaluation.lifted@.len() > 0
}

pub open spec fn opened_period_rule(
    policy: &PlatformBudgetPolicy, settings_revision: u64, result: Result<PlatformPeriodLedger, BudgetError>,
) -> bool {
    match result {
        Ok(ledger) => {
            &&& super::platform::ordered_timestamps(policy, ledger.period_start, ledger.period_end)
            &&& ledger.settings_revision == settings_revision
            &&& ledger.spent == 0 && ledger.reserved == 0 && ledger.adjustments == 0
            &&& ledger.cloud.is_none() && ledger.closures@.len() == 0
            &&& ledger.evaluated_at == 0 && ledger.revision == 0
        },
        Err(error) => super::platform::platform_period_bounds_rule(policy, Err(error)),
    }
}

pub open spec fn blocks_commitments(closures: Seq<Closure>) -> bool {
    super::spend::has_closure(closures, ClosureReason::SpendStop, closures.len() as int)
        || super::spend::has_closure(closures, ClosureReason::MeteringUnavailable, closures.len() as int)
}

pub open spec fn ledger_commitment_closed_rule(ledger: &PlatformPeriodLedger, result: bool) -> bool {
    result <==> blocks_commitments(ledger.closures@)
}

pub open spec fn ledger_registration_closed_rule(ledger: &PlatformPeriodLedger, result: bool) -> bool {
    result <==> ledger.closures@.len() > 0
}

pub open spec fn projected_cloud(
    policy: &PlatformBudgetPolicy, ledger: &PlatformPeriodLedger, now: u64,
) -> Option<int> {
    match (policy.cloud, ledger.cloud) {
        (Some(cloud), Some(observation)) => {
            let age = now as int - observation.observed_through;
            let projection = observation.units as int
                + (age * cloud.run_rate_units_per_day + 86_399) / 86_400;
            if age < 0 || age > cloud.max_observation_age_seconds || projection > i64::MAX {
                None
            } else {
                Some(projection)
            }
        },
        _ => None,
    }
}

pub open spec fn cloud_committed_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<u64, BudgetError>,
) -> bool {
    match (projected_cloud(policy, ledger, now), result) {
        (Some(expected), Ok(actual)) => actual == expected,
        (None, Err(BudgetError::Unavailable)) => true,
        _ => false,
    }
}

pub open spec fn committed_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<u64, BudgetError>,
) -> bool {
    match projected_cloud(policy, ledger, now) {
        Some(cloud) => {
            let total = ledger.spent as int + ledger.reserved + ledger.adjustments + cloud;
            match result {
                Ok(actual) => actual == total && total <= i64::MAX,
                Err(BudgetError::Unavailable) => total > i64::MAX,
                _ => false,
            }
        },
        None => result == Err(BudgetError::Unavailable),
    }
}

pub open spec fn same_period_evidence(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
) -> bool {
    &&& same_period_context(prior, current)
    &&& prior.period_end == current.period_end
}

pub open spec fn same_period_context(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
) -> bool {
    &&& prior.period_start == current.period_start
    &&& prior.settings_revision == current.settings_revision
    &&& prior.adjustments == current.adjustments
    &&& prior.cloud == current.cloud
    &&& prior.closures@ == current.closures@
    &&& prior.evaluated_at == current.evaluated_at
    &&& prior.revision == current.revision
}

pub open spec fn settled_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    reserved: u64, debit: u64, result: Result<(), BudgetError>,
) -> bool {
    let spent = prior.spent as int + debit;
    &&& same_period_evidence(prior, current)
    &&& if reserved <= prior.reserved && spent <= i64::MAX {
        result == Ok(()) && current.spent == spent && current.reserved as int + reserved == prior.reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.spent == prior.spent
            && current.reserved == prior.reserved
    }
}

pub open spec fn released_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    reserved: u64, result: Result<(), BudgetError>,
) -> bool {
    &&& same_period_evidence(prior, current)
    &&& current.spent == prior.spent
    &&& if reserved <= prior.reserved {
        result == Ok(()) && current.reserved as int + reserved == prior.reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.reserved == prior.reserved
    }
}

pub open spec fn retained_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger,
    extra: u64, result: Result<(), BudgetError>,
) -> bool {
    let reserved = prior.reserved as int + extra;
    &&& same_period_evidence(prior, current)
    &&& current.spent == prior.spent
    &&& if reserved <= i64::MAX {
        result == Ok(()) && current.reserved == reserved
    } else {
        result == Err(BudgetError::Unavailable) && current.reserved == prior.reserved
    }
}


pub open spec fn liability_rule(ledger: &PlatformPeriodLedger, result: bool) -> bool {
    result <==> ledger.spent > 0 || ledger.reserved > 0 || ledger.adjustments > 0
}

pub open spec fn adoptable_end(
    prior: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, end: u64,
) -> bool {
    &&& super::platform::ordered_timestamps(policy, prior.period_start, end)
    &&& (end == prior.period_end || liability_rule(prior, false))
}

pub open spec fn planned_period_end_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, result: Result<u64, BudgetError>,
) -> bool {
    match result {
        Ok(end) => adoptable_end(ledger, policy, end),
        Err(error) => {
            &&& !(exists|end: u64| #[trigger] adoptable_end(ledger, policy, end))
            &&& if exists|bounds: (u64, u64)| #[trigger] super::platform::platform_period_bounds_rule(policy, Ok(bounds)) {
                error == BudgetError::Unavailable
            } else {
                error == BudgetError::InvalidPolicy
            }
        },
    }
}

pub open spec fn adopted_period_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    result: Result<(), BudgetError>,
) -> bool {
    &&& same_period_context(prior, current)
    &&& prior.spent == current.spent && prior.reserved == current.reserved
    &&& match result {
        Ok(()) => planned_period_end_rule(prior, policy, Ok(current.period_end)),
        Err(error) => current.period_end == prior.period_end
            && planned_period_end_rule(prior, policy, Err(error)),
    }
}

pub open spec fn admissible_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    result: Result<(u64, u64), BudgetError>,
) -> bool {
    match result {
        Ok((end, amount)) => usable_spend(ledger, policy, now, end, amount),
        Err(error) => {
            &&& !(exists|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount))
            &&& if exists|end: u64| #[trigger] adoptable_end(ledger, policy, end) {
                error == BudgetError::Unavailable
            } else {
                planned_period_end_rule(ledger, policy, Err(error))
            }
        },
    }
}

pub open spec fn commitment_decision_rule(
    committed: u64, liability: u64, levels: SpendLevels, existing_warning: bool,
    result: CommitmentDecision,
) -> bool {
    let total = committed as int + liability;
    let fits = committed < levels.disposable && total <= levels.disposable;
    match result {
        CommitmentDecision::Unavailable => total > i64::MAX,
        CommitmentDecision::Exhausted { stop, warn } =>
            total <= i64::MAX && !fits && (stop <==> committed >= levels.disposable)
            && (warn <==> committed >= levels.warning && !existing_warning),
        CommitmentDecision::Allowed { total: updated, warn } =>
            total <= i64::MAX && fits && updated == total
            && (warn <==> total >= levels.warning && !existing_warning),
    }
}

pub open spec fn record_cloud_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, observation: CloudObservation,
    result: Result<(), BudgetError>,
) -> bool {
    let valid = prior.period_start <= observation.observed_through <= prior.period_end
        && observation.units <= i64::MAX;
    &&& current.period_start == prior.period_start && current.period_end == prior.period_end
    &&& current.settings_revision == prior.settings_revision
    &&& current.spent == prior.spent && current.reserved == prior.reserved
    &&& current.adjustments == prior.adjustments && current.closures@ == prior.closures@
    &&& current.evaluated_at == prior.evaluated_at && current.revision == prior.revision
    &&& if valid {
        let older = match prior.cloud {
            Some(old) => old.observed_through > observation.observed_through,
            None => false,
        };
        result == Ok(()) && current.cloud == if older { prior.cloud } else { Some(observation) }
    } else {
        result == Err(BudgetError::InvalidPolicy) && current.cloud == prior.cloud
    }
}

pub open spec fn closure_present(ledger: &PlatformPeriodLedger, reason: ClosureReason, result: bool) -> bool {
    result <==> super::spend::has_closure(ledger.closures@, reason, ledger.closures@.len() as int)
}

pub open spec fn closure_exists_rule(closures: Seq<Closure>, reason: ClosureReason, result: bool) -> bool {
    result <==> super::spend::has_closure(closures, reason, closures.len() as int)
}

pub open spec fn usable_spend(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64, end: u64, amount: u64,
) -> bool {
    adoptable_end(ledger, policy, end) && now < end && committed_rule(ledger, policy, now, Ok(amount))
}

pub open spec fn same_reason_rule(first: ClosureReason, second: ClosureReason, result: bool) -> bool {
    result <==> first == second
}

pub open spec fn closure_evidence_rule(
    reason: ClosureReason, now: u64, revision: u64, committed: u64, result: Closure,
) -> bool {
    result == closure_evidence(reason, now, revision, committed)
}

pub open spec fn refusal_evidence_rule(
    reason: BudgetError, committed: u64, revision: u64, now: u64,
    unavailable: bool, stop: bool, warn: bool, result: Refusal,
) -> bool {
    result.reason == reason && result.closures@ =~= planned_refusals(committed, revision, now, unavailable, stop, warn)
}

pub open spec fn unavailable_plan_rule(committed: u64, enter: bool, result: AdmissionPlan) -> bool {
    result == unavailable_decision(committed, enter)
}

pub open spec fn closure_evidence(reason: ClosureReason, now: u64, revision: u64, committed: u64) -> Closure {
    Closure { reason, since: now, settings_revision: revision, committed_at_entry: committed }
}

pub open spec fn planned_refusals(
    committed: u64, revision: u64, now: u64, unavailable: bool, stop: bool, warn: bool,
) -> Seq<Closure> {
    (if unavailable { seq![closure_evidence(ClosureReason::MeteringUnavailable, now, revision, committed)] } else { seq![] })
        + (if stop { seq![closure_evidence(ClosureReason::SpendStop, now, revision, committed)] } else { seq![] })
        + (if warn { seq![closure_evidence(ClosureReason::SpendWarning, now, revision, committed)] } else { seq![] })
}

pub open spec fn unavailable_decision(committed: u64, enter: bool) -> AdmissionPlan {
    AdmissionPlan::Refuse { reason: BudgetError::Unavailable, committed, unavailable: enter, stop: false, warn: false }
}

pub open spec fn commitment_plan_matches(
    usable: u64, end: u64, liability: u64, levels: SpendLevels, existing_warning: bool, result: AdmissionPlan,
) -> bool {
    let total = usable as int + liability;
    let fits = usable < levels.disposable && total <= levels.disposable;
    if total > i64::MAX {
        result == unavailable_decision(usable, true)
    } else if fits {
        result == AdmissionPlan::Approve {
            period_end: end, total: total as u64, warn: total >= levels.warning && !existing_warning,
        }
    } else {
        result == AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted, committed: usable, unavailable: false,
            stop: usable >= levels.disposable, warn: usable >= levels.warning && !existing_warning,
        }
    }
}

pub open spec fn plan_admission_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, liability: u64, now: u64,
    result: AdmissionPlan,
) -> bool {
    if closure_present(ledger, ClosureReason::SpendStop, true) {
        result == AdmissionPlan::Refuse {
            reason: BudgetError::PlatformExhausted, committed: 0, unavailable: false, stop: false, warn: false,
        }
    } else if closure_present(ledger, ClosureReason::MeteringUnavailable, true) {
        result == unavailable_decision(0, false)
    } else {
        let spend_exists = exists|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount);
        let levels_exist = exists|levels: SpendLevels| #[trigger] super::platform::platform_levels_rule(policy, Ok(levels));
        &&& (!spend_exists ==> result == unavailable_decision(0, true))
        &&& (forall|end: u64, amount: u64| #[trigger] usable_spend(ledger, policy, now, end, amount) ==> {
            &&& (!levels_exist ==> result == unavailable_decision(amount, true))
            &&& (forall|levels: SpendLevels| #[trigger] super::platform::platform_levels_rule(policy, Ok(levels)) ==>
                commitment_plan_matches(amount, end, liability, levels,
                    closure_present(ledger, ClosureReason::SpendWarning, true), result))
        })
    }
}

pub open spec fn admission_update_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, period_end: u64,
    liability: u64, revision: u64, now: u64, total: u64, warn: bool, entered: Seq<Closure>,
) -> bool {
    let reserved = prior.reserved as int + liability;
    &&& current.period_start == prior.period_start && current.period_end == period_end
    &&& current.settings_revision >= prior.settings_revision && current.settings_revision >= revision
    &&& (current.settings_revision == prior.settings_revision || current.settings_revision == revision)
    &&& current.reserved == if reserved > u64::MAX { u64::MAX as int } else { reserved }
    &&& current.spent == prior.spent && current.adjustments == prior.adjustments
    &&& current.cloud == prior.cloud && current.evaluated_at == prior.evaluated_at && current.revision == prior.revision
    &&& entered =~= if warn { seq![closure_evidence(ClosureReason::SpendWarning, now, revision, total)] } else { seq![] }
    &&& current.closures@ =~= prior.closures@ + entered
}

pub open spec fn admission_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    revision: u64, liability: u64, now: u64, result: Result<Vec<Closure>, Refusal>,
) -> bool {
    exists|plan: AdmissionPlan| #[trigger] plan_admission_rule(prior, policy, liability, now, plan)
        && match (plan, result) {
            (AdmissionPlan::Approve { period_end, total, warn }, Ok(entered)) =>
                admission_update_rule(prior, current, period_end, liability, revision, now, total, warn, entered@),
            (AdmissionPlan::Refuse { reason, committed, unavailable, stop, warn }, Err(refusal)) =>
                *prior == *current && refusal.reason == reason
                    && refusal.closures@ =~= planned_refusals(committed, revision, now, unavailable, stop, warn),
            _ => false,
        }
}



pub open spec fn evaluation_evidence_rule(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64,
    end: u64, evidence: Option<(u64, SpendLevels)>,
) -> bool {
    let valid_end = exists|end: u64| #[trigger] adoptable_end(ledger, policy, end);
    &&& if valid_end { adoptable_end(ledger, policy, end) } else { end == ledger.period_end }
    &&& evidence == expected_cloud_evidence(ledger, policy, now, end)
}

pub open spec fn expected_cloud_evidence(
    ledger: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, now: u64, end: u64,
) -> Option<(u64, SpendLevels)> {
    let warning = policy.period_cap as int * policy.warning_percent as int / 100;
    let stop = policy.period_cap as int * policy.stop_percent as int / 100;
    let disposable = stop - policy.protected_reserve - policy.lag_allowance;
    if let Some(cloud) = projected_cloud(policy, ledger, now) {
        let total = ledger.spent as int + ledger.reserved + ledger.adjustments + cloud;
        if adoptable_end(ledger, policy, end) && total <= i64::MAX
            && 0 < disposable && warning <= u64::MAX && stop <= u64::MAX
        {
            Some((total as u64, SpendLevels {
                warning: warning as u64, stop: stop as u64, disposable: disposable as u64,
            }))
        } else {
            None
        }
    } else {
        None
    }
}

pub open spec fn has_lift_revision(
    closures: Seq<Closure>, reason: ClosureReason, revision: u64, strict: bool, end: int,
) -> bool {
    exists|index: int| 0 <= index < end && (#[trigger] closures[index]).reason == reason
        && (if strict { closures[index].settings_revision < revision }
               else { closures[index].settings_revision <= revision })
}

pub open spec fn lift_allowed_rule(
    closures: Seq<Closure>, reason: ClosureReason, revision: u64, strict: bool, result: bool,
) -> bool {
    result <==> has_lift_revision(closures, reason, revision, strict, closures.len() as int)
}

pub open spec fn without_reason(closures: Seq<Closure>, reason: ClosureReason) -> Seq<Closure> {
    retained_prefix(closures, reason, closures.len())
}

pub open spec fn retained_prefix(closures: Seq<Closure>, reason: ClosureReason, end: nat) -> Seq<Closure>
    decreases end,
{
    if end == 0 {
        seq![]
    } else {
        let prefix = retained_prefix(closures, reason, (end - 1) as nat);
        let entry = closures[end - 1];
        if entry.reason == reason { prefix } else { prefix.push(entry) }
    }
}

pub open spec fn removed_closures_rule(prior: Seq<Closure>, current: Seq<Closure>, reason: ClosureReason) -> bool {
    current =~= without_reason(prior, reason)
}

pub open spec fn transition_effect(
    closures: Seq<Closure>, reason: ClosureReason, enter: bool, lift: bool, strict: bool,
    evidence: (u64, u64, u64),
) -> (Seq<Closure>, Seq<Closure>, Seq<ClosureReason>) {
    let active = super::spend::has_closure(closures, reason, closures.len() as int);
    if !active && enter {
        let entry = closure_evidence(reason, evidence.0, evidence.1, evidence.2);
        (closures.push(entry), seq![entry], seq![])
    } else if active && lift && has_lift_revision(closures, reason, evidence.1, strict, closures.len() as int) {
        (without_reason(closures, reason), seq![], seq![reason])
    } else {
        (closures, seq![], seq![])
    }
}

pub open spec fn transition_rule(
    prior: Seq<Closure>, current: Seq<Closure>, reason: ClosureReason, enter: bool, lift: bool,
    strict: bool, evidence: (u64, u64, u64), previous: &Evaluation, result: &Evaluation,
) -> bool {
    let (retained, entered, lifted) = transition_effect(prior, reason, enter, lift, strict, evidence);
    &&& current =~= retained
    &&& result.entered@ =~= previous.entered@ + entered
    &&& result.lifted@ =~= previous.lifted@ + lifted
}

pub open spec fn evaluate_closures_rule(
    prior: Seq<Closure>, current: Seq<Closure>, end: u64,
    evidence: Option<(u64, SpendLevels)>, now: u64, revision: u64, result: Evaluation,
) -> bool {
    let fault = evidence.is_none() || now >= end;
    let committed = if let Some((amount, _)) = evidence { amount } else { 0 };
    let facts = (now, revision, committed);
    let (metered, meter_entries, meter_lifts) =
        transition_effect(prior, ClosureReason::MeteringUnavailable, fault, !fault, false, facts);
    if let Some((_, levels)) = evidence {
        let (warned, warning_entries, warning_lifts) =
            transition_effect(metered, ClosureReason::SpendWarning,
                committed >= levels.warning, committed < levels.warning, true, facts);
        let (stopped, stop_entries, stop_lifts) =
            transition_effect(warned, ClosureReason::SpendStop,
                committed >= levels.disposable, committed < levels.disposable, true, facts);
        &&& current =~= stopped
        &&& result.entered@ =~= meter_entries + warning_entries + stop_entries
        &&& result.lifted@ =~= meter_lifts + warning_lifts + stop_lifts
    } else {
        &&& current =~= metered
        &&& result.entered@ =~= meter_entries
        &&& result.lifted@ =~= meter_lifts
    }
}

pub open spec fn applied_evaluation_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, evidence: Option<(u64, SpendLevels)>,
    now: u64, revision: u64, result: Evaluation,
) -> bool {
    &&& current.period_start == prior.period_start && current.period_end == prior.period_end
    &&& current.revision == prior.revision && current.adjustments == prior.adjustments
    &&& current.cloud == prior.cloud && current.spent == prior.spent && current.reserved == prior.reserved
    &&& current.evaluated_at == now
    &&& current.settings_revision >= prior.settings_revision && current.settings_revision >= revision
    &&& (current.settings_revision == prior.settings_revision || current.settings_revision == revision)
    &&& evaluate_closures_rule(prior.closures@, current.closures@, prior.period_end, evidence, now, revision, result)
}

pub open spec fn evaluation_rule(
    prior: &PlatformPeriodLedger, current: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy,
    revision: u64, now: u64, result: Result<Evaluation, BudgetError>,
) -> bool {
    &&& current.period_start == prior.period_start && current.revision == prior.revision
    &&& current.spent == prior.spent && current.reserved == prior.reserved
    &&& current.adjustments == prior.adjustments && current.cloud == prior.cloud
    &&& current.evaluated_at == now
    &&& current.settings_revision >= prior.settings_revision && current.settings_revision >= revision
    &&& (current.settings_revision == prior.settings_revision || current.settings_revision == revision)
    &&& match result {
        Ok(evaluation) => {
            let evidence = expected_cloud_evidence(prior, policy, now, current.period_end);
            &&& evaluation_evidence_rule(prior, policy, now, current.period_end, evidence)
            &&& evaluate_closures_rule(prior.closures@, current.closures@, current.period_end,
                evidence, now, revision, evaluation)
        },
        Err(_) => false,
    }
}


pub open spec fn copy_closure_order_rule(saved: Seq<Closure>, copied: Seq<Closure>) -> bool {
    copied == saved
}

pub open spec fn copy_period_rule(ledger: &PlatformPeriodLedger, copy: &PlatformPeriodLedger) -> bool {
    same_period_evidence(ledger, copy) && copy.spent == ledger.spent && copy.reserved == ledger.reserved
}

pub open spec fn admission_preview_rule(
    prior: &PlatformPeriodLedger, policy: &PlatformBudgetPolicy, revision: u64, now: u64,
    result: Result<PlatformAdmissionState, BudgetError>,
) -> bool {
    match result {
        Ok(state) => {
            &&& state.configured && state.operator_control is Open
            &&& state.closures@.take(prior.closures@.len() as int) =~= prior.closures@
            &&& exists|snapshot: PlatformPeriodLedger, evaluated: PlatformPeriodLedger, evaluation: Evaluation|
                #[trigger] evaluation_rule(&snapshot, &evaluated, policy, revision, now, Ok(evaluation))
                    && copy_period_rule(prior, &snapshot)
                    && state.closures@ =~= prior.closures@ + evaluation.entered@
        },
        Err(_) => false,
    }
}

}

#[path = "period_review_client.rs"]
mod period_review_client;
