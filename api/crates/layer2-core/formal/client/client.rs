use layer2_core::guild_shares::launch::grant_rules::*;
use vstd::prelude::*;

mod binding_cases;
mod capacity_activation_readback_client;
mod capacity_activation_records_client;
mod prepared_lineage_client;
mod prepared_lineage_projection_client;

include!("completed_turn_client.rs");
include!("funding_client.rs");
include!("lease_client.rs");
include!("open_send_client.rs");
include!("retirement_debt_client.rs");
include!("prompt_start_client.rs");
include!("pause_fences_client.rs");
include!("pause_authority_client.rs");
include!("pause_child_client.rs");
include!("pause_marker_client.rs");
include!("pause_logs_client.rs");
include!("lifecycle_write_client.rs");

verus! {

pub fn check_binding() {
    let grant = GrantBinding { owner: "a", workspace: "w", share: "s", agent: "x", version: 2 };
    let share = GrantBinding { owner: "a", workspace: "w", share: "s", agent: "y", version: 2 };
    let refused = binding_matches(grant, share, true);
    assert(!refused); // checks grant_binding_result with check_binding in grant_binding_and_command_scope
    let grant = GrantBinding { owner: "a", workspace: "w", share: "s", agent: "x", version: 2 };
    let share = GrantBinding { owner: "a", workspace: "w", share: "s", agent: "x", version: 2 };
    let accepted = binding_matches(grant, share, true);
    assert(accepted);
}

pub fn check_question_state() {
    let revoked = question_state(false, Some(false));
    assert(!revoked); // checks grant_question_state_result with check_question_state in grant_question_state_distinguishes_exhaustion
    let exhausted = question_state(false, Some(true));
    assert(exhausted);
    let active = question_state(true, None);
    assert(active);
}

pub fn check_start_gate() {
    let unrelated = start_gate(false, true, 20, 20);
    assert(unrelated is NotCovered); // checks grant_start_gate_result with check_start_gate in grant_start_refusal_priority
    let expired = start_gate(true, true, 20, 20);
    assert(expired is Expired);
    let total = start_gate(true, false, 20, 20);
    assert(total is TotalLimitReached);
    let ready = start_gate(true, false, 19, 20);
    assert(ready is Continue);
}

pub fn check_count() {
    let daily = count_start(19, 5, 20, 5);
    assert(daily is DailyLimitReached); // checks grant_count_result with check_count in grant_count_and_day_rollover
    let counted = count_start(19, 4, 20, 5);
    assert(counted == CountStart::Counted { total: 20, daily: 5 });
}

pub fn check_usage_day() {
    let yesterday = usage_today("2026-12-23", "2026-12-24", 9);
    assert(yesterday == 0); // checks grant_usage_day_result with check_usage_day in grant_count_and_day_rollover
    let same = usage_today("2026-12-24", "2026-12-24", 9);
    assert(same == 9);
}
}

verus! {

pub fn check_command_binding() {
    let grant = CommandGrant { id: "ggr_a", agent: "agt_a", owner: "owner-a", mapping_version: 2 };
    let evidence = CommandEvidence {
        grant_id: Some("ggr_a"), agent: "agt_a", person_owner: Some("owner-a"),
        direct_api_actor: Some("owner-a"), policy_revision: 1, grant_revision: Some(2),
        replay_principal_present: false, api_source: true, continuation_present: false,
    };
    let accepted = command_binding(grant, evidence);
    assert(accepted);

    let grant = CommandGrant { id: "ggr_a", agent: "agt_a", owner: "owner-a", mapping_version: 2 };
    let evidence = CommandEvidence {
        grant_id: Some("ggr_a"), agent: "agt_a", person_owner: Some("owner-a"),
        direct_api_actor: Some("owner-b"), policy_revision: 1, grant_revision: Some(2),
        replay_principal_present: false, api_source: true, continuation_present: false,
    };
    let foreign = command_binding(grant, evidence);
    assert(!foreign); // checks command_binding_result with check_command_binding in grant_binding_and_command_scope
}

pub fn check_grant_message() {
    let text = grant_message(true, true, false, true);
    assert(text);
    let unrelated = grant_message(true, true, true, true);
    assert(!unrelated); // checks grant_message_result with check_grant_message in grant_message_only_accepts_plain_append
}

}

verus! {

pub fn check_grant_expiry() {
    let bad = grant_expiry(50, None);
    assert(bad is Unreadable);
    let now = grant_expiry(50, Some(50));
    assert(now is NotFuture); // checks grant_expiry_result with check_grant_expiry in grant_expiry_and_disable_witness
    let exactly_thirty_days = grant_expiry(50, Some(2592050));
    assert(exactly_thirty_days is Valid);
    let late = grant_expiry(50, Some(2592051));
    assert(late is TooFar);
}

pub fn check_grant_disabled() {
    let unknown = grant_disabled(Some(100), None);
    assert(!unknown); // checks grant_disabled_result with check_grant_disabled in grant_expiry_and_disable_witness
    let unchanged = grant_disabled(Some(100), Some(100));
    assert(!unchanged);
    let newly_named = grant_disabled(None, Some(200));
    assert(newly_named);
    let different = grant_disabled(Some(100), Some(99));
    assert(different);
}

}

#[path = "ledger_maintenance_validation_client.rs"]
mod ledger_maintenance_validation_client;

#[path = "agent_ledger_recovery_validation_client.rs"]
mod agent_ledger_recovery_validation_client;

mod prepared_home_equality_client;

mod runtime_history_client;
