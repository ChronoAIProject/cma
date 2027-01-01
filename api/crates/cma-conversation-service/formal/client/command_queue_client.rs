use cma_conversation_service::agent_command_service::admission_rules::{Authority, Decision, Owner, Policy, Work};
use cma_conversation_service::agent_command_service::queue_rules::{
    cancels_at_once, cancels_first_message, continuation_end, fences_custody, last_edit, opens_response, queue_seconds,
    reserved_revision, same_edit_scope, source_ended, unpaid_refusal, EditScope, FirstMessage,
};
use cma_conversation_service::agent_command_service::reading_rules::Actor;
use vstd::prelude::*;

verus! {
    pub fn only_a_message_opens_a_response() {
        let message = opens_response(Work::Message);
        let steer = opens_response(Work::Steer);
        let stop = opens_response(Work::Interrupt);
        let answer = opens_response(Work::Answer(Decision::Allow));
        assert(message && !steer && !stop && !answer); // checks opens_response_rule with command_queue_client::only_a_message_opens_a_response in command_service_rules::only_a_message_opens_a_response
    }

    pub fn a_binding_sets_only_the_time_of_messages() {
        let bound = queue_seconds(Work::Message, Some(900), 300);
        let plain = queue_seconds(Work::Message, None, 300);
        let stop = queue_seconds(Work::Interrupt, Some(900), 300);
        assert(bound == 900 && plain == 300 && stop == 300); // checks queue_seconds_rule with command_queue_client::a_binding_sets_only_the_time_of_messages in command_service_rules::a_binding_sets_only_the_time_of_messages
    }

    pub fn a_given_revision_is_kept(observed: u64) {
        let given = reserved_revision(Some(4), observed);
        let absent = reserved_revision(None, observed);
        assert(given == 4 && absent == observed); // checks reserved_revision_rule with command_queue_client::a_given_revision_is_kept in command_service_rules::a_given_revision_is_kept
    }

    pub fn paid_work_is_always_fenced(confirmed: bool) {
        let paid = fences_custody(true, confirmed);
        let failed = fences_custody(false, false);
        let plain = fences_custody(false, true);
        assert(paid && failed && !plain); // checks fences_custody_rule with command_queue_client::paid_work_is_always_fenced in command_service_rules::paid_work_is_always_fenced
    }

    pub fn an_unpaid_command_needs_its_receipt(admitted: bool) {
        let paid = unpaid_refusal(true, admitted);
        let free = unpaid_refusal(false, admitted);
        assert(paid == !admitted && !free); // checks unpaid_refusal_rule with command_queue_client::an_unpaid_command_needs_its_receipt in command_service_rules::an_unpaid_command_needs_its_receipt
    }

    pub fn the_last_edit_ends_the_attempts() {
        let first = last_edit(1, 3);
        let last = last_edit(3, 3);
        let beyond = last_edit(4, 3);
        assert(!first && last && beyond); // checks last_edit_rule with command_queue_client::the_last_edit_ends_the_attempts in command_service_rules::the_last_edit_ends_the_attempts
    }

    pub fn an_edit_keeps_its_scope(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let scope = EditScope {
            agent_created_at: text, workspace: text, workspace_created_at: Some(text), worktree: text, runtime_generation: Some(2),
            actor: Actor::Human { subject: text }, owner: Owner { person: true, subject: text },
            authority: Authority { id: text, policy_revision: 3, grant_revision: None, replay_principal: None },
            policy: Policy { sandbox: text, sandbox_created_at: text, revision: 4 },
        };
        let same = same_edit_scope(scope, scope);
        let created = same_edit_scope(EditScope { agent_created_at: "a", ..scope }, EditScope { agent_created_at: "b", ..scope });
        let workspace = same_edit_scope(EditScope { workspace: "a", ..scope }, EditScope { workspace: "b", ..scope });
        let replaced = same_edit_scope(EditScope { workspace_created_at: Some("a"), ..scope }, EditScope { workspace_created_at: Some("b"), ..scope });
        let removed = same_edit_scope(scope, EditScope { workspace_created_at: None, ..scope });
        let worktree = same_edit_scope(EditScope { worktree: "a", ..scope }, EditScope { worktree: "b", ..scope });
        let runtime = same_edit_scope(scope, EditScope { runtime_generation: Some(3), ..scope });
        let stopped = same_edit_scope(scope, EditScope { runtime_generation: None, ..scope });
        let actor = same_edit_scope(scope, EditScope { actor: Actor::Api { subject: text, delegation: None }, ..scope });
        let owner = same_edit_scope(scope, EditScope { owner: Owner { person: false, subject: text }, ..scope });
        let authority = same_edit_scope(scope, EditScope { authority: Authority { policy_revision: 4, ..scope.authority }, ..scope });
        let policy = same_edit_scope(scope, EditScope { policy: Policy { revision: 5, ..scope.policy }, ..scope });
        assert(same && !created && !workspace && !replaced && !removed && !worktree && !runtime && !stopped && !actor && !owner && !authority && !policy); // checks same_edit_scope_rule with command_queue_client::an_edit_keeps_its_scope in command_service_rules::an_edit_keeps_its_scope
    }

    pub fn only_a_waiting_first_message_is_named(command: &str, response: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let message = FirstMessage { waits: true, command, response: Some(response) };
        let named = cancels_first_message(Some(message), command, response);
        let absent = cancels_first_message(None, command, response);
        let sent = cancels_first_message(Some(FirstMessage { waits: false, ..message }), command, response);
        let silent = cancels_first_message(Some(FirstMessage { response: None, ..message }), command, response);
        let other = cancels_first_message(Some(FirstMessage { command: "a", ..message }), "b", response);
        let answer = cancels_first_message(Some(FirstMessage { response: Some("a"), ..message }), command, "b");
        assert(named && !absent && !sent && !silent && !other && !answer); // checks cancels_first_message_rule with command_queue_client::only_a_waiting_first_message_is_named in command_service_rules::only_a_waiting_first_message_is_named
    }

    pub fn a_first_message_needs_its_owner(agent: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let plain = cancels_at_once(false, None, agent);
        let owned = cancels_at_once(true, Some(agent), agent);
        let unowned = cancels_at_once(true, None, agent);
        let other = cancels_at_once(true, Some("a"), "b");
        assert(plain && owned && !unowned && !other); // checks cancels_at_once_rule with command_queue_client::a_first_message_needs_its_owner in command_service_rules::a_first_message_needs_its_owner
    }

    pub fn an_ended_source_is_refused() {
        let open = source_ended(11, 10);
        let now = source_ended(10, 10);
        let past = source_ended(9, 10);
        assert(!open && now && past); // checks source_ended_rule with command_queue_client::an_ended_source_is_refused in command_service_rules::an_ended_source_is_refused
    }

    pub fn a_continuation_waits_at_most_a_day() {
        let short = continuation_end(50, 10);
        let long = continuation_end(100_000, 10);
        let edge = continuation_end(u64::MAX, u64::MAX);
        assert(short == 50 && long == 86_410 && edge == u64::MAX); // checks continuation_end_rule with command_queue_client::a_continuation_waits_at_most_a_day in command_service_rules::a_continuation_waits_at_most_a_day
    }
}
