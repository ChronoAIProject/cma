use vstd::prelude::*;
use cma_conversation_service::settings_replay::rules::{earlier_byte, replay_lease, replay_operation, replay_runtime, replay_settings, AgentStatus, ReplayOperation, RuntimeBinding, SettingFields, WorkerLease};

verus! {

pub fn check_replay_runtime(expected: RuntimeBinding<'_>, observed: RuntimeBinding<'_>) {
    proof { reveal_strlit("a"); reveal_strlit("c"); reveal_strlit("d"); }
    let binding = RuntimeBinding { agent: "a", conversation: "c", generation: 8 };
    let exact = replay_runtime(binding, binding);
    let changed = replay_runtime(binding, RuntimeBinding { conversation: "d", ..binding });
    let result = replay_runtime(expected, observed);
    assert(exact && !changed && (result <==> observed.agent@ == expected.agent@ && observed.conversation@ == expected.conversation@ && observed.generation == expected.generation)); // checks replay_runtime_rule with settings_replay_client::check_replay_runtime in settings_replay::settings_replay_boundaries
}

pub fn check_replay_lease(holder: &str, fence: u64, at: &[u8], lease: Option<WorkerLease<'_>>) {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let expiry: &[u8] = &[50, 48, 51];
    let before_at: &[u8] = &[50, 48, 50];
    let after_at: &[u8] = &[50, 49];
    let future = WorkerLease { holder: "owner", fence: 7, expires_at: expiry };
    proof {
        assert(earlier_byte(before_at@, expiry@, 2));
        assert forall|i: int| !#[trigger] earlier_byte(expiry@, expiry@, i) by {};
        assert forall|i: int| !#[trigger] earlier_byte(after_at@, expiry@, i) by {
            if 0 <= i < after_at@.len() { assert(i == 0 || i == 1); }
        }
    }
    let before = replay_lease("owner", 7, before_at, Some(future));
    let at_expiry = replay_lease("owner", 7, expiry, Some(future));
    let after = replay_lease("owner", 7, after_at, Some(future));
    let foreign = replay_lease("other", 7, &[50u8, 48], Some(future));
    let result = replay_lease(holder, fence, at, lease);
    assert(before && !at_expiry && !after && !foreign && (result ==> lease is Some && holder@ == lease->Some_0.holder@ && fence == lease->Some_0.fence)); // checks replay_lease_rule with settings_replay_client::check_replay_lease in settings_replay::settings_replay_boundaries
}

pub fn check_replay_settings(before: Option<SettingFields<'_>>, after: Option<SettingFields<'_>>) {
    let settings = SettingFields { model: "model", effort: 1, permission: 2, prompt: None };
    let same = replay_settings(Some(settings), Some(settings));
    assert(same); // checks replay_settings_rule with settings_replay_client::check_replay_settings in settings_replay::settings_replay_preserves_fields_and_operation
    let changed = replay_settings(Some(settings), Some(SettingFields { permission: 1, ..settings }));
    assert(!changed);
    let captured_empty_prompt = SettingFields { prompt: Some(""), ..settings };
    let different_prompt = replay_settings(Some(settings), Some(captured_empty_prompt));
    assert(!different_prompt);
    let observed = replay_settings(before, after);
    assert(observed && before is Some ==> after is Some && before->Some_0.effort == after->Some_0.effort);
}

pub fn check_replay_operation(current: Option<ReplayOperation>) {
    let retained = Some(ReplayOperation { sequence: 2, generation: 3 });
    let exact = replay_operation(true, AgentStatus::Ready, false, true, None, 2, 3, retained);
    assert(exact); // checks replay_operation_rule with settings_replay_client::check_replay_operation in settings_replay::settings_replay_preserves_fields_and_operation
    let wrong_generation = replay_operation(true, AgentStatus::Ready, false, true, None, 2, 4, retained);
    assert(!wrong_generation);
    let in_turn = replay_operation(true, AgentStatus::Ready, false, true, Some(8), 2, 3, retained);
    assert(!in_turn);
    let observed = replay_operation(true, AgentStatus::Ready, false, true, None, 2, 3, current);
    assert(observed ==> current is Some && current->Some_0.sequence == 2 && current->Some_0.generation == 3);
}


pub fn check_changed_system_prompt() {
    use cma_conversation_service::settings_replay::rules::changed_system_prompt;
    let changed = changed_system_prompt(None, Some(""));
    assert(changed); // checks changed_system_prompt_rule with settings_replay_client::check_changed_system_prompt in settings_replay::settings_prompt_changes_keep_absence_distinct_from_empty
    let unchanged = changed_system_prompt(Some("instructions"), Some("instructions"));
    assert(!unchanged);
}


pub fn check_settings_prompt_support(reply: Option<bool>) {
    use cma_conversation_service::settings_replay::rules::settings_prompt_support;
    let absent = settings_prompt_support(None);
    assert(!absent); // checks settings_prompt_support_rule with settings_replay_client::check_settings_prompt_support in settings_replay::settings_prompt_support_requires_an_affirmative_runtime_reply
    let confirmed = settings_prompt_support(Some(true));
    assert(confirmed);
    let supported = settings_prompt_support(reply);
    assert(supported ==> reply == Some(true));
}

}
