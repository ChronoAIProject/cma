verus! {

pub open spec fn request_id_byte(byte: u8) -> bool {
    (b'A' <= byte <= b'Z') || (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9')
        || byte == b'-' || byte == b':' || byte == b'_'
}

pub open spec fn request_id_admitted_rule(turn_sequence: u64, request_id: &[u8], admitted: bool) -> bool {
    admitted == (turn_sequence != 0 && 1 <= request_id@.len() <= 160
        && forall |i: int| 0 <= i < request_id@.len() ==> request_id_byte(#[trigger] request_id@[i]))
}

pub open spec fn request_spend_plan_rule(evidence: RequestSpendEvidence, plan: RequestBudgetPlan) -> bool {
    let parent = if evidence.final_usage_known || evidence.parent_observed >= evidence.parent_reserved {
        evidence.parent_observed as int
    } else {
        evidence.parent_reserved as int
    };
    let held = evidence.reserved as int + evidence.liability as int;
    let unavailable = evidence.bound_violated || held > u64::MAX;
    let total = parent + evidence.spent as int + held;
    let exhausted = total > evidence.current_limit || total > evidence.parent_limit;
    match plan {
        RequestBudgetPlan::Unavailable => unavailable,
        RequestBudgetPlan::Exhausted => !unavailable && exhausted,
        RequestBudgetPlan::Allow(next) => !unavailable && !exhausted && next as int == held,
    }
}

pub open spec fn request_call_plan_rule(
    parent_calls: Option<u64>, calls: u64, current_limit: u64, parent_limit: u64, plan: RequestBudgetPlan,
) -> bool {
    let unavailable = parent_calls.is_none() || calls == u64::MAX;
    let total = parent_calls.unwrap() as int + calls as int + 1;
    let exhausted = total > current_limit || total > parent_limit;
    match plan {
        RequestBudgetPlan::Unavailable => unavailable,
        RequestBudgetPlan::Exhausted => !unavailable && exhausted,
        RequestBudgetPlan::Allow(next) => !unavailable && !exhausted && next as int == calls as int + 1,
    }
}

pub open spec fn same_request_hold(
    left: RequestHoldEvidence<'_>, right: RequestHoldEvidence<'_>,
) -> bool {
    &&& left.agent@ == right.agent@
    &&& left.turn == right.turn
    &&& left.request_id@ == right.request_id@
    &&& left.model@ == right.model@
    &&& left.input_bytes == right.input_bytes
    &&& left.max_output_tokens == right.max_output_tokens
    &&& left.fingerprint@ == right.fingerprint@
    &&& left.input_tokens_bound == right.input_tokens_bound
}

pub open spec fn request_settlement_plan_rule(
    stored: RequestHoldEvidence<'_>, hold: RequestHoldEvidence<'_>, previous: Option<(u64, u64)>,
    observed: (u64, u64), plan: RequestSettlementPlan,
) -> bool {
    let same = same_request_hold(stored, hold);
    match plan {
        RequestSettlementPlan::Apply => same && previous.is_none(),
        RequestSettlementPlan::Replay => same && previous == Some(observed),
        RequestSettlementPlan::Unavailable => !same || (previous.is_some() && previous != Some(observed)),
    }
}

pub open spec fn request_settlement_balances_rule(
    before: RequestSettlementBalances, amount: RequestSettlementAmount, next: Option<RequestSettlementBalances>,
) -> bool {
    let fits = amount.release <= before.owner_reserved && amount.release <= before.turn_reserved
        && before.owner_spent as int + amount.debit as int <= i64::MAX
        && before.turn_spent as int + amount.debit as int <= i64::MAX;
    &&& next.is_some() == fits
    &&& match next {
        None => true,
        Some(values) => {
            &&& values.owner_reserved as int == before.owner_reserved as int - amount.release as int
            &&& values.turn_reserved as int == before.turn_reserved as int - amount.release as int
            &&& values.owner_spent as int == before.owner_spent as int + amount.debit as int
            &&& values.turn_spent as int == before.turn_spent as int + amount.debit as int
            &&& values.bound_violated == (before.bound_violated
                || amount.observed_input > amount.input_bound || amount.observed_output > amount.output_bound)
        }
    }
}

pub open spec fn request_hold_available_rule<T>(row: Option<&T>, fresh: bool) -> bool {
    fresh == row.is_none()
}

pub open spec fn request_source_allowed_rule(status: AgentStatus, sequence: u64, last_sequence: u64, allowed: bool) -> bool {
    allowed == (!(status is Deleted) && sequence <= last_sequence)
}

pub open spec fn request_model_index_rule(models: &[RequestModelPolicy], model: &str, selected: Option<usize>) -> bool {
    match selected {
        None => forall |i: int| 0 <= i < models@.len() ==> (#[trigger] models@[i]).model@ != model@,
        Some(index) => index < models@.len() && models@[index as int].model@ == model@
            && forall |i: int| 0 <= i < index ==> (#[trigger] models@[i]).model@ != model@,
    }
}

pub open spec fn request_parent_allowed_rule(
    parent: RequestParentEvidence<'_>, authority: RequestParentAuthority<'_>, allowed: bool,
) -> bool {
    allowed == (parent.agent@ == authority.agent@ && parent.owner@ == authority.owner@
        && parent.turn == Some(authority.turn) && parent.settled
        && parent.input_units == authority.input_units && parent.output_units == authority.output_units
        && parent.timezone@ == authority.timezone@)
}

pub open spec fn request_input_bound_rule(bytes: u64, overhead: u64, bound: Option<u64>) -> bool {
    let sum = bytes as int + overhead as int;
    match bound {
        Some(value) => value as int == sum,
        None => sum > u64::MAX,
    }
}

pub open spec fn request_owner_prices_match_rule(
    retained: Option<[u64; 2]>, input: u64, output: u64, matched: bool,
) -> bool {
    matched == (retained matches Some(prices) && prices@[0] == input && prices@[1] == output)
}

pub open spec fn request_budget_key_rule(kind: RequestKeyKind, agent: &str, suffix: &str, key: Seq<char>) -> bool {
    let prefix = match kind {
        RequestKeyKind::Hold => "request:"@,
        RequestKeyKind::Turn => "request-turn:"@,
    };
    key =~= prefix + agent@ + seq![':'] + suffix@
}

pub open spec fn request_owner_plan_rule<P>(owner_policy: Option<P>, plan: RequestOwnerPlan<P>) -> bool {
    match plan {
        RequestOwnerPlan::Unbudgeted => owner_policy.is_none(),
        RequestOwnerPlan::Budgeted(policy) => owner_policy == Some(policy),
    }
}

}
