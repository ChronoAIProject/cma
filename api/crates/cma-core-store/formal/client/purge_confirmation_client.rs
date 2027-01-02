use cma_core_store::operation_rules::purge_confirmation::*;
use vstd::prelude::*;

verus! {

pub fn check_purge_header(operation: &str, incoming: &u32, settled: &u32, foreign: &u32)
    requires operation@.len() > 0, *incoming == *settled, *foreign != *settled,
{
    let header = PurgeHeader {
        operation, observation_generation: 2, agent_revision: 3,
        authority: 6, agent_fence: 5, originating_fence: 4,
    };
    let exact = purge_header_matches(incoming, settled, header, |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    let wrong = purge_header_matches(foreign, settled, header, |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    let stale = purge_header_matches(incoming, settled, PurgeHeader { authority: 5, ..header }, |left: &u32, right: &u32| -> (equal: bool) ensures equal == (*left == *right) { *left == *right });
    assert(exact && !wrong && !stale); // checks purge_header_result with purge_confirmation_client::check_purge_header in purge_confirmation::purge_header_and_receiver_keep_original_authority
}

pub fn check_purge_origin(sandbox: &str, workspace: &str, home: &str, boot: &str, foreign: &str)
    requires home@.len() > 0, boot@.len() > 0, sandbox@ != foreign@,
{
    let origin = PurgeOrigin {
        stored_fence: 4, signed_fence: 4,
        receiver_sandbox: sandbox, agent_sandbox: sandbox,
        receiver_workspace: Some(workspace), agent_workspace: workspace, home, boot,
    };
    let exact = purge_origin_matches(origin);
    let wrong = purge_origin_matches(PurgeOrigin { receiver_sandbox: foreign, ..origin });
    let missing = purge_origin_matches(PurgeOrigin { receiver_workspace: None, ..origin });
    let fence = purge_origin_matches(PurgeOrigin { stored_fence: 5, ..origin });
    assert(exact && !wrong && !missing && !fence); // checks purge_origin_result with purge_confirmation_client::check_purge_origin in purge_confirmation::purge_header_and_receiver_keep_original_authority
}

pub fn check_purge_boot(boot: &str, other: &str, runtime: &str, empty: &str)
    requires boot@ != other@, runtime@.len() > 0, empty@.len() == 0,
{
    let exact = purge_boot_matches(boot, boot, runtime);
    let foreign = purge_boot_matches(other, boot, runtime);
    let missing = purge_boot_matches(boot, boot, empty);
    assert(exact && !foreign && !missing); // checks purge_boot_result with purge_confirmation_client::check_purge_boot in purge_confirmation::purge_header_and_receiver_keep_original_authority
}

pub fn check_purge_runtime(runtime: &str, other: &str)
    requires runtime@ != other@,
{
    let exact = purge_runtime_matches(runtime, runtime, 2);
    let wrong = purge_runtime_matches(other, runtime, 2);
    let zero = purge_runtime_matches(runtime, runtime, 0);
    assert(exact && !wrong && !zero); // checks purge_runtime_result with purge_confirmation_client::check_purge_runtime in purge_confirmation::purge_header_and_receiver_keep_original_authority
}

pub fn check_purge_generation() {
    let exact = purge_generation_matches(2, 2, 3);
    let foreign = purge_generation_matches(3, 2, 3);
    let zero = purge_generation_matches(2, 2, 0);
    assert(exact && !foreign && !zero); // checks purge_generation_result with purge_confirmation_client::check_purge_generation in purge_confirmation::purge_header_and_receiver_keep_original_authority
}

pub fn check_purge_fields(exact: &str, other: &str, empty: &str)
    requires exact@ != other@, exact@.len() > 0, empty@.len() == 0,
{
    proof { reveal_strlit("agent_slot"); reveal_strlit("other"); }
    let epoch = purge_field_matches(PurgeField::OwnerEpoch { observed: 2, expected: 2 });
    let bad_epoch = purge_field_matches(PurgeField::OwnerEpoch { observed: 1, expected: 2 });
    let member = purge_field_matches(PurgeField::OwnerMember(exact));
    let absent_member = purge_field_matches(PurgeField::OwnerMember(empty));
    let action = purge_field_matches(PurgeField::ActionKey { observed: exact, expected: exact });
    let wrong_action = purge_field_matches(PurgeField::ActionKey { observed: other, expected: exact });
    let fence = purge_field_matches(PurgeField::AuthorityFence { observed: 7, expected: 7 });
    let wrong_fence = purge_field_matches(PurgeField::AuthorityFence { observed: 6, expected: 7 });
    let kind = purge_field_matches(PurgeField::Kind("agent_slot"));
    let wrong_kind = purge_field_matches(PurgeField::Kind("other"));
    let slot = purge_field_matches(PurgeField::Slot { observed: exact, expected: exact });
    let wrong_slot = purge_field_matches(PurgeField::Slot { observed: other, expected: exact });
    let zero = purge_field_matches(PurgeField::SurvivingProcesses(0));
    let living = purge_field_matches(PurgeField::SurvivingProcesses(1));
    assert(epoch && !bad_epoch && member && !absent_member && action && !wrong_action && fence && !wrong_fence && kind && !wrong_kind && slot && !wrong_slot && zero && !living); // checks purge_field_result with purge_confirmation_client::check_purge_fields in purge_confirmation::purge_fields_keep_each_original_refusal
}

pub fn check_purge_log(agent: &str, wrong_agent: &str, kind: &u32, expected: &u32, foreign: &u32)
    requires agent@ != wrong_agent@, *kind == *expected, *foreign != *expected,
{
    let log = PurgeLog { agent, expected_agent: agent, sequence: 2, last_sequence: 2, kind, expected_kind: expected };
    let exact = purge_log_matches(&log, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    let foreign_log = PurgeLog { agent: wrong_agent, ..log };
    let wrong = purge_log_matches(&foreign_log, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    let foreign_kind = PurgeLog { kind: foreign, ..log };
    let bad_kind = purge_log_matches(&foreign_kind, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(exact && !wrong && !bad_kind); // checks purge_log_result with purge_confirmation_client::check_purge_log in purge_confirmation::purge_records_preserve_exact_log_event_and_failure_time
}

pub fn check_purge_event(sandbox: &str, wrong_sandbox: &str, kind: &u32, agent: &u32, foreign: &u32)
    requires sandbox@ != wrong_sandbox@, *kind == *agent, *foreign != *agent,
{
    let event = PurgeEvent { sandbox, expected_sandbox: sandbox, sequence: 2, kind, agent };
    let exact = purge_event_matches(&event, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    let misplaced_event = PurgeEvent { sandbox: wrong_sandbox, ..event };
    let wrong = purge_event_matches(&misplaced_event, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    let foreign_kind = PurgeEvent { kind: foreign, ..event };
    let bad_kind = purge_event_matches(&foreign_kind, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b });
    assert(exact && !wrong && !bad_kind); // checks purge_event_result with purge_confirmation_client::check_purge_event in purge_confirmation::purge_records_preserve_exact_log_event_and_failure_time
}

pub fn check_purge_failure_time(code: &u32, unavailable: &u32, wrong: &u32, at: String, wrong_at: String, log: &str, event: &str)
    requires *code == *unavailable, *wrong != *unavailable, at@ == log@, at@ == event@,
{
    let ghost original = at;
    let exact = purge_failure_time(code, unavailable, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b }, at, log, event);
    let refused = purge_failure_time(wrong, unavailable, |a: &u32, b: &u32| -> (same: bool) ensures same == (*a == *b) { *a == *b }, wrong_at, log, event);
    assert(exact == Some(original) && refused is None); // checks purge_failure_time_result with purge_confirmation_client::check_purge_failure_time in purge_confirmation::purge_records_preserve_exact_log_event_and_failure_time
}

proof fn purge_header_matches_has_one_answer<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    observed: &'a D, settled: &'a D, header: PurgeHeader<'_>, same: Same, a: bool, b: bool,
)
    requires purge_pair_answers(observed, settled, same),
        purge_header_result(observed, settled, &header, same, a),
        purge_header_result(observed, settled, &header, same, b),
    ensures a == b,
{}

proof fn purge_log_matches_has_one_answer<'a, K, Same: FnOnce(&'a K, &'a K) -> bool>(
    log: &PurgeLog<'a, K>, same: Same, a: bool, b: bool,
)
    requires purge_log_answers(log, same),
        purge_log_result(log, same, a), purge_log_result(log, same, b),
    ensures a == b,
{}

proof fn purge_event_matches_has_one_answer<'a, K, A, Match: FnOnce(&'a K, &'a A) -> bool>(
    event: &PurgeEvent<'a, K, A>, matches_kind: Match, a: bool, b: bool,
)
    requires purge_event_answers(event, matches_kind),
        purge_event_result(event, matches_kind, a), purge_event_result(event, matches_kind, b),
    ensures a == b,
{}

proof fn purge_failure_time_has_one_answer<'a, C, Same: FnOnce(&'a C, &'a C) -> bool>(
    code: &'a C, expected_code: &'a C, same: Same, failure_at: String, log_at: &str, event_at: &str,
    a: Option<String>, b: Option<String>,
)
    requires purge_pair_answers(code, expected_code, same),
        purge_failure_time_result(code, expected_code, same, &failure_at, log_at, event_at, a),
        purge_failure_time_result(code, expected_code, same, &failure_at, log_at, event_at, b),
    ensures a == b,
{}

}
