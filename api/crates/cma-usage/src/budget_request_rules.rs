use cma_platform::budget::RequestModelPolicy;
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_request_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures request_id_admitted_rule(turn_sequence, request_id, admitted)
))]
pub fn request_id_admitted(turn_sequence: u64, request_id: &[u8]) -> bool {
    if turn_sequence == 0 || request_id.is_empty() || request_id.len() > 160 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= request_id.len(), 0 < turn_sequence, 0 < request_id.len() <= 160,
            forall |i: int| 0 <= i < index ==> request_id_byte(#[trigger] request_id@[i]),
        decreases request_id.len() - index
    ))]
    while index < request_id.len() {
        let byte = request_id[index];
        if !((b'A' <= byte && byte <= b'Z')
            || (b'a' <= byte && byte <= b'z')
            || (b'0' <= byte && byte <= b'9')
            || byte == b'-'
            || byte == b':'
            || byte == b'_')
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestBudgetPlan {
    Unavailable,
    Exhausted,
    Allow(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestSpendEvidence {
    pub bound_violated: bool,
    pub final_usage_known: bool,
    pub parent_observed: u64,
    pub parent_reserved: u64,
    pub spent: u64,
    pub reserved: u64,
    pub current_limit: u64,
    pub parent_limit: u64,
    pub liability: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures request_spend_plan_rule(evidence, plan)))]
pub fn request_spend_plan(evidence: RequestSpendEvidence) -> RequestBudgetPlan {
    if evidence.bound_violated {
        return RequestBudgetPlan::Unavailable;
    }
    let parent = if evidence.final_usage_known || evidence.parent_observed >= evidence.parent_reserved {
        evidence.parent_observed
    } else {
        evidence.parent_reserved
    };
    let Some(reserved) = evidence.reserved.checked_add(evidence.liability) else {
        return RequestBudgetPlan::Unavailable;
    };
    let Some(spent) = parent.checked_add(evidence.spent) else {
        return RequestBudgetPlan::Exhausted;
    };
    let Some(total) = spent.checked_add(reserved) else {
        return RequestBudgetPlan::Exhausted;
    };
    if total > evidence.current_limit || total > evidence.parent_limit {
        RequestBudgetPlan::Exhausted
    } else {
        RequestBudgetPlan::Allow(reserved)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures request_call_plan_rule(parent_calls, calls, current_limit, parent_limit, plan)
))]
pub fn request_call_plan(parent_calls: Option<u64>, calls: u64, current_limit: u64, parent_limit: u64) -> RequestBudgetPlan {
    let parent = match parent_calls {
        Some(value) => value,
        None => return RequestBudgetPlan::Unavailable,
    };
    let Some(calls) = calls.checked_add(1) else {
        return RequestBudgetPlan::Unavailable;
    };
    let Some(total) = parent.checked_add(calls) else {
        return RequestBudgetPlan::Exhausted;
    };
    if total > current_limit || total > parent_limit {
        RequestBudgetPlan::Exhausted
    } else {
        RequestBudgetPlan::Allow(calls)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestHoldEvidence<'a> {
    pub agent: &'a str,
    pub turn: u64,
    pub request_id: &'a str,
    pub model: &'a str,
    pub input_bytes: u64,
    pub max_output_tokens: u64,
    pub fingerprint: &'a str,
    pub input_tokens_bound: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestSettlementPlan {
    Apply,
    Replay,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures request_settlement_plan_rule(stored, hold, previous, observed, plan)
))]
pub fn request_settlement_plan(
    stored: RequestHoldEvidence<'_>,
    hold: RequestHoldEvidence<'_>,
    previous: Option<(u64, u64)>,
    observed: (u64, u64),
) -> RequestSettlementPlan {
    if stored.agent != hold.agent
        || stored.turn != hold.turn
        || stored.request_id != hold.request_id
        || stored.model != hold.model
        || stored.input_bytes != hold.input_bytes
        || stored.max_output_tokens != hold.max_output_tokens
        || stored.fingerprint != hold.fingerprint
        || stored.input_tokens_bound != hold.input_tokens_bound
    {
        return RequestSettlementPlan::Unavailable;
    }
    match previous {
        None => RequestSettlementPlan::Apply,
        Some((input, output)) if input == observed.0 && output == observed.1 => RequestSettlementPlan::Replay,
        Some(_) => RequestSettlementPlan::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestSettlementBalances {
    pub owner_reserved: u64,
    pub owner_spent: u64,
    pub turn_reserved: u64,
    pub turn_spent: u64,
    pub bound_violated: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestSettlementAmount {
    pub release: u64,
    pub debit: u64,
    pub observed_input: u64,
    pub observed_output: u64,
    pub input_bound: u64,
    pub output_bound: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures request_settlement_balances_rule(before, amount, next)))]
pub fn request_settlement_balances(
    before: RequestSettlementBalances,
    amount: RequestSettlementAmount,
) -> Option<RequestSettlementBalances> {
    let owner_total = before.owner_spent as u128 + amount.debit as u128;
    let turn_total = before.turn_spent as u128 + amount.debit as u128;
    if before.owner_reserved < amount.release
        || before.turn_reserved < amount.release
        || owner_total > i64::MAX as u128
        || turn_total > i64::MAX as u128
    {
        return None;
    }
    Some(RequestSettlementBalances {
        owner_reserved: before.owner_reserved - amount.release,
        owner_spent: owner_total as u64,
        turn_reserved: before.turn_reserved - amount.release,
        turn_spent: turn_total as u64,
        bound_violated: before.bound_violated
            || amount.observed_input > amount.input_bound
            || amount.observed_output > amount.output_bound,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures request_hold_available_rule(row, fresh)))]
pub fn request_hold_available<T>(row: Option<&T>) -> bool {
    row.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures request_source_allowed_rule(status, sequence, last_sequence, allowed)
))]
pub fn request_source_allowed(status: AgentStatus, sequence: u64, last_sequence: u64) -> bool {
    !matches!(status, AgentStatus::Deleted) && sequence <= last_sequence
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures request_model_index_rule(models, model, selected)))]
pub fn request_model_index(models: &[RequestModelPolicy], model: &str) -> Option<usize> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= models.len(),
            forall |j: int| 0 <= j < i ==> (#[trigger] models@[j]).model@ != model@,
        decreases models.len() - i
    ))]
    while i < models.len() {
        if models[i].model.as_str() == model {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestParentEvidence<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub turn: Option<u64>,
    pub settled: bool,
    pub input_units: u64,
    pub output_units: u64,
    pub timezone: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestParentAuthority<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub turn: u64,
    pub input_units: u64,
    pub output_units: u64,
    pub timezone: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures request_parent_allowed_rule(parent, authority, allowed)))]
pub fn request_parent_allowed(parent: RequestParentEvidence<'_>, authority: RequestParentAuthority<'_>) -> bool {
    parent.agent == authority.agent
        && parent.owner == authority.owner
        && parent.turn == Some(authority.turn)
        && parent.settled
        && parent.input_units == authority.input_units
        && parent.output_units == authority.output_units
        && parent.timezone == authority.timezone
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures request_input_bound_rule(bytes, overhead, bound)))]
pub fn request_input_bound(bytes: u64, overhead: u64) -> Option<u64> {
    bytes.checked_add(overhead)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures request_owner_prices_match_rule(retained, input, output, matched)
))]
pub fn request_owner_prices_match(retained: Option<[u64; 2]>, input: u64, output: u64) -> bool {
    match retained {
        Some(prices) => prices[0] == input && prices[1] == output,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RequestKeyKind {
    Hold,
    Turn,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures request_budget_key_rule(kind, agent, suffix, key@)))]
pub fn request_budget_key(kind: RequestKeyKind, agent: &str, suffix: &str) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("request:");
        reveal_strlit("request-turn:");
    }
    let mut key = match kind {
        RequestKeyKind::Hold => "request:".to_owned(),
        RequestKeyKind::Turn => "request-turn:".to_owned(),
    };
    key.push_str(agent);
    key.push(':');
    key.push_str(suffix);
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestOwnerPlan<P> {
    Unbudgeted,
    Budgeted(P),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures request_owner_plan_rule(owner_policy, plan)))]
pub fn request_owner_plan<P>(owner_policy: Option<P>) -> RequestOwnerPlan<P> {
    match owner_policy {
        None => RequestOwnerPlan::Unbudgeted,
        Some(policy) => RequestOwnerPlan::Budgeted(policy),
    }
}
