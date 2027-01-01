use cma_platform::budget::RequestModelPolicy;
use cma_sandbox_domain::status::AgentStatus;
use cma_usage::budget_request_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_request_id_admitted_rule() {
    let id = [b'Z', b'a', b'0', b'-', b':', b'_'];
    let invalid = [b'/'];
    let non_ascii = [195u8, 169u8];
    let allowed = request_id_admitted(1, &id);
    let refused = request_id_admitted(1, &invalid);
    let zero_turn = request_id_admitted(0, &id);
    let empty = request_id_admitted(1, &[]);
    let unicode = request_id_admitted(1, &non_ascii);
    proof {
        assert forall |i: int| 0 <= i < id@.len() implies request_id_byte(#[trigger] id@[i]) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5);
        }
        assert(!request_id_byte(invalid@[0]));
        assert(!request_id_byte(non_ascii@[0]));
    }
    assert(allowed && !refused && !zero_turn && !empty && !unicode); // checks request_id_admitted_rule as request_id_admitted with budget_request_rules::check_request_id_admitted_rule in budget_request_boundary::request_identity_and_keys_use_original_coordinates
}

pub fn check_request_spend_plan_rule() {
    let old = request_spend_plan(RequestSpendEvidence {
        bound_violated: false, final_usage_known: false, parent_observed: 1, parent_reserved: 20,
        spent: 7, reserved: 2, current_limit: 31, parent_limit: 100, liability: 3,
    });
    let settled = request_spend_plan(RequestSpendEvidence {
        bound_violated: false, final_usage_known: true, parent_observed: 1, parent_reserved: 20,
        spent: 7, reserved: 2, current_limit: 31, parent_limit: 100, liability: 3,
    });
    let impossible = request_spend_plan(RequestSpendEvidence {
        bound_violated: false, final_usage_known: true, parent_observed: 1, parent_reserved: 20,
        spent: 7, reserved: u64::MAX, current_limit: 31, parent_limit: 100, liability: 3,
    });
    assert(old is Exhausted && (settled matches RequestBudgetPlan::Allow(amount) && amount == 5) // checks request_spend_plan_rule as request_spend_plan with budget_request_rules::check_request_spend_plan_rule in budget_request_boundary::request_admission_preserves_spend_and_call_precedence
        && impossible is Unavailable);
}

pub fn check_request_call_plan_rule() {
    let retained = request_call_plan(Some(2), 2, 10, 5);
    let over_parent = request_call_plan(Some(2), 2, 10, 4);
    let missing = request_call_plan(None, 0, 10, 10);
    let overflow = request_call_plan(Some(u64::MAX), 1, u64::MAX, u64::MAX);
    assert((retained matches RequestBudgetPlan::Allow(count) && count == 3) // checks request_call_plan_rule as request_call_plan with budget_request_rules::check_request_call_plan_rule in budget_request_boundary::request_admission_preserves_spend_and_call_precedence
        && over_parent is Exhausted && missing is Unavailable && overflow is Exhausted);
}
pub fn check_request_settlement_plan_rule() {
    let replay = request_settlement_plan(
        RequestHoldEvidence { agent: "agent", turn: 1, request_id: "r", model: "m", input_bytes: 11,
            max_output_tokens: 17, fingerprint: "fp-one", input_tokens_bound: 13 },
        RequestHoldEvidence { agent: "agent", turn: 1, request_id: "r", model: "m", input_bytes: 11,
            max_output_tokens: 17, fingerprint: "fp-one", input_tokens_bound: 13 },
        Some((3, 7)), (3, 7),
    );
    let changed = request_settlement_plan(
        RequestHoldEvidence { agent: "agent", turn: 1, request_id: "r", model: "m", input_bytes: 11,
            max_output_tokens: 17, fingerprint: "fp-one", input_tokens_bound: 13 },
        RequestHoldEvidence { agent: "agent", turn: 1, request_id: "r", model: "m", input_bytes: 11,
            max_output_tokens: 17, fingerprint: "fp-two", input_tokens_bound: 13 },
        Some((3, 7)), (3, 7),
    );
    proof {
        reveal_strlit("fp-one");
        reveal_strlit("fp-two");
    }
    assert(replay is Replay && changed is Unavailable); // checks request_settlement_plan_rule as request_settlement_plan with budget_request_rules::check_request_settlement_plan_rule in budget_request_boundary::settlement_matches_the_hold_and_original_usage
}

pub fn check_request_settlement_balances_rule() {
    let exact = request_settlement_balances(
        RequestSettlementBalances { owner_reserved: 50, owner_spent: 51, turn_reserved: 20, turn_spent: 19, bound_violated: false },
        RequestSettlementAmount { release: 17, debit: 13, observed_input: 4, observed_output: 11, input_bound: 4, output_bound: 10 },
    );
    let underfunded = request_settlement_balances(
        RequestSettlementBalances { owner_reserved: 50, owner_spent: 51, turn_reserved: 16, turn_spent: 19, bound_violated: false },
        RequestSettlementAmount { release: 17, debit: 13, observed_input: 4, observed_output: 11, input_bound: 4, output_bound: 10 },
    );
    assert(exact.is_some() && exact.unwrap().owner_reserved == 33 && exact.unwrap().owner_spent == 64 // checks request_settlement_balances_rule as request_settlement_balances with budget_request_rules::check_request_settlement_balances_rule in budget_request_boundary::settlement_balances_keep_the_original_debit_and_signed_bounds
        && exact.unwrap().turn_reserved == 3 && exact.unwrap().turn_spent == 32
        && exact.unwrap().bound_violated && underfunded.is_none());
}


pub fn check_request_hold_available_rule() {
    let missing = request_hold_available::<u8>(None);
    let retained = request_hold_available(Some(&7u8));
    assert(missing && !retained); // checks request_hold_available_rule as request_hold_available with budget_request_rules::check_request_hold_available_rule in budget_request_boundary::request_identity_and_keys_use_original_coordinates
}

pub fn check_request_source_allowed_rule() {
    let boundary = request_source_allowed(AgentStatus::Deleting, 4, 4);
    let gone = request_source_allowed(AgentStatus::Deleted, 4, 4);
    let future = request_source_allowed(AgentStatus::Ready, 5, 4);
    assert(boundary && !gone && !future); // checks request_source_allowed_rule as request_source_allowed with budget_request_rules::check_request_source_allowed_rule in budget_request_boundary::request_authority_requires_the_original_agent_and_parent
}

pub fn check_request_model_index_rule() {
    let models = [
        RequestModelPolicy { model: "a".to_owned(), input_overhead_tokens: 10 },
        RequestModelPolicy { model: "b".to_owned(), input_overhead_tokens: 20 },
        RequestModelPolicy { model: "b".to_owned(), input_overhead_tokens: 30 },
    ];
    let chosen = request_model_index(&models, "b");
    let missing = request_model_index(&models, "c");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("c");
        assert forall |i: int| 0 <= i < models@.len() implies (#[trigger] models@[i]).model@ != "c"@ by {
            assert(i == 0 || i == 1 || i == 2);
        }
    }
    assert(chosen == Some(1usize) && missing.is_none()); // checks request_model_index_rule as request_model_index with budget_request_rules::check_request_model_index_rule in budget_request_boundary::request_authority_requires_the_original_agent_and_parent
}

pub fn check_request_parent_allowed_rule() {
    let allowed = request_parent_allowed(
        RequestParentEvidence { agent: "agent", owner: "owner", turn: Some(7), settled: true, input_units: 3, output_units: 5, timezone: "UTC" },
        RequestParentAuthority { agent: "agent", owner: "owner", turn: 7, input_units: 3, output_units: 5, timezone: "UTC" },
    );
    let timezone_mismatch = request_parent_allowed(
        RequestParentEvidence { agent: "agent", owner: "owner", turn: Some(7), settled: true, input_units: 3, output_units: 5, timezone: "UTC" },
        RequestParentAuthority { agent: "agent", owner: "owner", turn: 7, input_units: 3, output_units: 5, timezone: "EST" },
    );
    let other_owner = request_parent_allowed(
        RequestParentEvidence { agent: "agent", owner: "other", turn: Some(7), settled: true, input_units: 3, output_units: 5, timezone: "UTC" },
        RequestParentAuthority { agent: "agent", owner: "owner", turn: 7, input_units: 3, output_units: 5, timezone: "UTC" },
    );
    proof {
        reveal_strlit("UTC");
        reveal_strlit("EST");
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert(allowed && !timezone_mismatch && !other_owner); // checks request_parent_allowed_rule as request_parent_allowed with budget_request_rules::check_request_parent_allowed_rule in budget_request_boundary::request_authority_requires_the_original_agent_and_parent
}

pub fn check_request_input_bound_rule() {
    let bound = request_input_bound(13, 29);
    let exact = request_input_bound(u64::MAX - 29, 29);
    let overflow = request_input_bound(u64::MAX - 28, 29);
    assert(bound == Some(42u64) && exact == Some(u64::MAX) && overflow.is_none()); // checks request_input_bound_rule as request_input_bound with budget_request_rules::check_request_input_bound_rule in budget_request_boundary::request_admission_preserves_spend_and_call_precedence
}

pub fn check_request_owner_prices_match_rule() {
    let exact = request_owner_prices_match(Some([3, 5]), 3, 5);
    let changed_output = request_owner_prices_match(Some([3, 5]), 3, 7);
    let missing = request_owner_prices_match(None, 3, 5);
    assert(exact && !changed_output && !missing); // checks request_owner_prices_match_rule as request_owner_prices_match with budget_request_rules::check_request_owner_prices_match_rule in budget_request_boundary::settlement_matches_the_hold_and_original_usage
}

pub fn check_request_budget_key_rule(agent: &str, suffix: &str) {
    let hold = request_budget_key(RequestKeyKind::Hold, agent, suffix);
    let turn = request_budget_key(RequestKeyKind::Turn, agent, suffix);
    let first = request_budget_key(RequestKeyKind::Hold, "a", "b");
    let second = request_budget_key(RequestKeyKind::Turn, "b", "a");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("request:");
        reveal_strlit("request-turn:");
    }
    assert((hold@ =~= "request:"@ + agent@ + seq![':'] + suffix@) // checks request_budget_key_rule as request_budget_key with budget_request_rules::check_request_budget_key_rule in budget_request_boundary::request_identity_and_keys_use_original_coordinates
        && (turn@ =~= "request-turn:"@ + agent@ + seq![':'] + suffix@)
        && first@[8] == 'a' && second@[13] == 'b');
}

pub fn check_request_owner_plan_rule() {
    let missing = request_owner_plan::<u8>(None);
    let enabled = request_owner_plan(Some(9u8));
    assert(missing is Unbudgeted && (enabled matches RequestOwnerPlan::Budgeted(policy) && policy == 9u8)); // checks request_owner_plan_rule as request_owner_plan with budget_request_rules::check_request_owner_plan_rule in budget_request_boundary::request_authority_requires_the_original_agent_and_parent
}

}
