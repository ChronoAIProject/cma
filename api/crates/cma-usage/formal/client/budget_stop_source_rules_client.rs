use cma_usage::budget::{Closure, ClosureReason};
use cma_usage::budget_stop_source_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_platform_stop_hint_rule() {
    let unknown = platform_stop_hint(None);
    let disabled = platform_stop_hint(Some(false));
    let enabled = platform_stop_hint(Some(true));
    assert(unknown && !disabled && enabled); // checks platform_stop_hint_rule as platform_stop_hint with budget_stop_source_rules::check_platform_stop_hint_rule in budget_stop_source_boundary::scheduling_hint_keeps_missing_disabled_and_unreadable_distinct
}

pub fn check_platform_stop_seed_rule() {
    let bad_read = platform_stop_seed::<u8, u8>(Err(7));
    let no_row = platform_stop_seed::<u8, u8>(Ok(None));
    let disabled = platform_stop_seed::<u8, u8>(Ok(Some(None)));
    let enabled = platform_stop_seed::<u8, u8>(Ok(Some(Some(3))));
    assert(bad_read.is_none() && no_row == Some(false) && disabled == Some(false) && enabled == Some(true)); // checks platform_stop_seed_rule as platform_stop_seed with budget_stop_source_rules::check_platform_stop_seed_rule in budget_stop_source_boundary::scheduling_hint_keeps_missing_disabled_and_unreadable_distinct
}

pub fn check_platform_stop_cache_key_rule() {
    let matching = platform_stop_cache_key(Some(("feb", &7u8)), "feb");
    let adjacent = platform_stop_cache_key(Some(("feb", &7u8)), "mar");
    proof {
        reveal_strlit("feb");
        reveal_strlit("mar");
    }
    assert(matching.is_some() && *matching.unwrap() == 7 && adjacent.is_none()); // checks platform_stop_cache_key_rule as platform_stop_cache_key with budget_stop_source_rules::check_platform_stop_cache_key_rule in budget_stop_source_boundary::cached_stop_checks_the_original_period_and_strict_ttl
}

pub fn check_platform_stop_cache_age_rule() {
    let before = platform_stop_cache_age(4, true);
    let open = platform_stop_cache_age(4, false);
    let boundary = platform_stop_cache_age(5, true);
    assert(before == Some(true) && open == Some(false) && boundary.is_none()); // checks platform_stop_cache_age_rule as platform_stop_cache_age with budget_stop_source_rules::check_platform_stop_cache_age_rule in budget_stop_source_boundary::cached_stop_checks_the_original_period_and_strict_ttl
}

pub fn check_budget_stop_active_turn_rule() {
    let current = budget_stop_active_turn(Some(7), 7, Some(13));
    let stale = budget_stop_active_turn(Some(6), 7, Some(13));
    let missing = budget_stop_active_turn(Some(7), 7, None);
    assert(current == Some(13u64) && stale.is_none() && missing.is_none()); // checks budget_stop_active_turn_rule as budget_stop_active_turn with budget_stop_source_rules::check_budget_stop_active_turn_rule in budget_stop_source_boundary::stop_inputs_keep_actual_generation_turn_and_parent_coordinates
}

pub fn check_budget_stop_parent_rule() {
    let valid = budget_stop_parent(
        StopParentEvidence { agent: "agent", owner: "owner", turn: Some(7), settled: false }, "agent", "owner", 7,
    );
    let settled = budget_stop_parent(
        StopParentEvidence { agent: "agent", owner: "owner", turn: Some(7), settled: true }, "agent", "owner", 7,
    );
    let wrong_owner = budget_stop_parent(
        StopParentEvidence { agent: "agent", owner: "owner", turn: Some(7), settled: false }, "agent", "other", 7,
    );
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    assert(valid && !settled && !wrong_owner); // checks budget_stop_parent_rule as budget_stop_parent with budget_stop_source_rules::check_budget_stop_parent_rule in budget_stop_source_boundary::stop_inputs_keep_actual_generation_turn_and_parent_coordinates
}

pub fn check_budget_stop_owner_exhausted_rule() {
    let at_limit = budget_stop_owner_exhausted(13, 7, 20);
    let over = budget_stop_owner_exhausted(13, 8, 20);
    let overflow = budget_stop_owner_exhausted(u64::MAX, 1, u64::MAX);
    assert(!at_limit && over && overflow); // checks budget_stop_owner_exhausted_rule as budget_stop_owner_exhausted with budget_stop_source_rules::check_budget_stop_owner_exhausted_rule in budget_stop_source_boundary::owner_exhaustion_and_root_stop_keep_distinct_existing_boundaries
}
pub fn check_platform_stop_noted_rule() {
    let disabled = platform_stop_noted(false);
    let enabled = platform_stop_noted(true);
    assert(disabled == Some(false) && enabled == Some(true)); // checks platform_stop_noted_rule as platform_stop_noted with budget_stop_source_rules::check_platform_stop_noted_rule in budget_stop_source_boundary::scheduling_hint_keeps_missing_disabled_and_unreadable_distinct
}

pub fn check_budget_stop_missing_parent_rule() {
    let unknown_owner = budget_stop_missing_parent::<u8>(None);
    let configured = budget_stop_missing_parent(Some(&7u8));
    assert(unknown_owner.is_none() && (configured is Some && configured.unwrap() is Unavailable)); // checks budget_stop_missing_parent_rule as budget_stop_missing_parent with budget_stop_source_rules::check_budget_stop_missing_parent_rule in budget_stop_source_boundary::stop_inputs_keep_actual_generation_turn_and_parent_coordinates
}

pub fn check_budget_stop_root_closed_rule() {
    let warning = Closure { reason: ClosureReason::SpendWarning, since: 17, settings_revision: 3, committed_at_entry: 50 };
    let stop = Closure { reason: ClosureReason::SpendStop, since: 17, settings_revision: 3, committed_at_entry: 70 };
    let warnings = [warning];
    let stopped = [stop];
    let missing = budget_stop_root_closed(None);
    let open = budget_stop_root_closed(Some(&warnings));
    let closed = budget_stop_root_closed(Some(&stopped));
    proof {
        assert forall |i: int| 0 <= i < warnings@.len() implies !(#[trigger] warnings@[i].reason is SpendStop) by {
            assert(i == 0);
        }
        assert(stopped@[0].reason is SpendStop);
    }
    assert(!missing && !open && closed); // checks budget_stop_root_closed_rule as budget_stop_root_closed with budget_stop_source_rules::check_budget_stop_root_closed_rule in budget_stop_source_boundary::owner_exhaustion_and_root_stop_keep_distinct_existing_boundaries
}

pub fn check_budget_stop_receipt_key_rule(agent: &str, turn: &str) {
    let general = budget_stop_receipt_key(agent, turn);
    let witness = budget_stop_receipt_key("agent", "7");
    proof {
        reveal_strlit("stop:");
        reveal_strlit("agent");
        reveal_strlit("7");
    }
    assert((general@ =~= "stop:"@ + agent@ + seq![':'] + turn@) // checks budget_stop_receipt_key_rule as budget_stop_receipt_key with budget_stop_source_rules::check_budget_stop_receipt_key_rule in budget_stop_source_boundary::stop_inputs_keep_actual_generation_turn_and_parent_coordinates
        && witness@[5] == 'a' && witness@[11] == '7');
}

pub fn check_budget_stop_settings_fields_rule() {
    let both = budget_stop_settings_fields(Some(17u8), Some(31u64));
    let owner_only = budget_stop_settings_fields::<u8, u64>(None, Some(52));
    assert(both.platform == Some(17u8) && both.owner == Some(31u64) // checks budget_stop_settings_fields_rule as budget_stop_settings_fields with budget_stop_source_rules::check_budget_stop_settings_fields_rule in budget_stop_source_boundary::scheduling_hint_keeps_missing_disabled_and_unreadable_distinct
        && owner_only.platform.is_none() && owner_only.owner == Some(52u64));
}

pub fn check_budget_stop_agent_fields_rule() {
    let agent = budget_stop_agent_fields(12u8, 24u32, Some(5), Some(7));
    let idle = budget_stop_agent_fields(19u8, 26u32, Some(6), None);
    assert(agent.id == 12u8 && agent.owner == 24u32 && agent.runtime_generation == Some(5u64) // checks budget_stop_agent_fields_rule as budget_stop_agent_fields with budget_stop_source_rules::check_budget_stop_agent_fields_rule in budget_stop_source_boundary::stop_inputs_keep_actual_generation_turn_and_parent_coordinates
        && agent.active_turn == Some(7u64) && idle.runtime_generation == Some(6u64) && idle.active_turn.is_none());
}

pub fn check_platform_stop_cache_entry_rule() {
    let result = platform_stop_cache_entry("feb".to_owned(), true, 17u64);
    let open = platform_stop_cache_entry("mar".to_owned(), false, 19u64);
    proof {
        reveal_strlit("feb");
        reveal_strlit("mar");
    }
    assert(result.period_key@ == "feb"@ && result.closed && result.read_at == 17u64 // checks platform_stop_cache_entry_rule as platform_stop_cache_entry with budget_stop_source_rules::check_platform_stop_cache_entry_rule in budget_stop_source_boundary::cached_stop_checks_the_original_period_and_strict_ttl
        && open.period_key@ == "mar"@ && !open.closed && open.read_at == 19u64);
}

}
