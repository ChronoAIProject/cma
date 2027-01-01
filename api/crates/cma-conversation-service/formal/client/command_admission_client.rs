use cma_conversation_service::agent_command_service::admission_rules::{
    changed_observation, changed_target, conflict_recovery, direct_caller, direct_command, direct_supported, first_lookup,
    may_refresh, new_stop, own_command, pinned_binding, recovered_receipt, recovers_receipt, refresh_decision, repeats_admission,
    same_authority, same_owner, same_policy, task_refused, wakes_worker, Authority, Decision, Direct, Observation, Owner, Policy,
    Predecessor, Recovery, Refresh, RefreshRefusal, StoreEnd, Work,
};
use cma_conversation_service::agent_command_service::caller_rules::{Caller, Credential, Interface};
use cma_conversation_service::agent_command_worker::waiting_rules::WorkState;
use vstd::prelude::*;

verus! {
    pub fn a_pinned_policy_meets_its_revision(revision: u64) {
        let open = pinned_binding(None, Some(revision), true, true);
        let same = pinned_binding(Some(Some(7)), Some(7), true, true);
        let moved = pinned_binding(Some(Some(7)), Some(8), false, false);
        let gone = pinned_binding(Some(Some(7)), None, false, false);
        let checked = pinned_binding(Some(None), Some(revision), true, true);
        let plain = pinned_binding(Some(None), Some(revision), false, true);
        let trusting = pinned_binding(Some(None), Some(revision), true, false);
        let unbound = pinned_binding(Some(None), None, true, true);
        assert(open && same && !moved && !gone && !checked && plain && trusting && unbound); // checks pinned_binding_rule with command_admission_client::a_pinned_policy_meets_its_revision in command_service_rules::a_pinned_policy_meets_its_revision
    }

    pub fn a_task_needs_both_consents(may_answer: bool) {
        let plain = task_refused(false, may_answer, true);
        let answer = task_refused(true, true, true);
        let forbidden = task_refused(true, false, true);
        let unconsented = task_refused(false, may_answer, false);
        assert(!plain && !answer && forbidden && unconsented); // checks task_refused_rule with command_admission_client::a_task_needs_both_consents in command_service_rules::a_task_needs_both_consents
    }

    pub fn a_refused_command_is_looked_up_first(asked: bool) {
        let paid = first_lookup(true, false, asked);
        let refused = first_lookup(false, true, asked);
        let own = first_lookup(false, false, true);
        let plain = first_lookup(false, false, false);
        assert(paid is AnyInterface && refused is AnyInterface && own is SameInterface && plain is Skip); // checks first_lookup_rule with command_admission_client::a_refused_command_is_looked_up_first in command_service_rules::a_refused_command_is_looked_up_first
    }

    pub fn the_last_attempt_is_not_refreshed() {
        let first = may_refresh(Refresh::Creation, 0, 3);
        let second = may_refresh(Refresh::Retained, 1, 3);
        let last = may_refresh(Refresh::RetainedControl, 2, 3);
        let beyond = may_refresh(Refresh::Retained, 9, 3);
        let disabled = may_refresh(Refresh::Disabled, 0, 3);
        assert(first && second && !last && !beyond && !disabled); // checks may_refresh_rule with command_admission_client::the_last_attempt_is_not_refreshed in command_service_rules::the_last_attempt_is_not_refreshed
    }

    pub fn only_a_known_abort_is_repeated(may: bool) {
        let aborted = repeats_admission(StoreEnd::KnownAborted, may);
        let uncertain = repeats_admission(StoreEnd::Unavailable, true);
        let conflict = repeats_admission(StoreEnd::Conflict, true);
        let created = repeats_admission(StoreEnd::Created, true);
        assert(aborted == may && !uncertain && !conflict && !created); // checks repeats_admission_rule with command_admission_client::only_a_known_abort_is_repeated in command_service_rules::only_a_known_abort_is_repeated
    }

    pub fn only_an_unbound_api_message_recovers(revision: u64) {
        let message = recovers_receipt(None, None, Interface::Api, Work::Message);
        let pinned = recovers_receipt(Some(None), None, Interface::Api, Work::Message);
        let bound = recovers_receipt(None, Some(revision), Interface::Api, Work::Message);
        let page = recovers_receipt(None, None, Interface::UserInterface, Work::Message);
        let stop = recovers_receipt(None, None, Interface::Api, Work::Interrupt);
        assert(message && !pinned && !bound && !page && !stop); // checks recovers_receipt_rule with command_admission_client::only_an_unbound_api_message_recovers in command_service_rules::only_an_unbound_api_message_recovers
    }

    pub fn a_lost_answer_is_uncertain() {
        let lost = conflict_recovery(StoreEnd::Unavailable);
        let conflict = conflict_recovery(StoreEnd::Conflict);
        let aborted = conflict_recovery(StoreEnd::KnownAborted);
        let created = conflict_recovery(StoreEnd::Created);
        let undecided = conflict_recovery(StoreEnd::Undecided);
        let refused = conflict_recovery(StoreEnd::Refused);
        assert(lost is Uncertain && conflict is Stale && aborted is Stale && created is Keep && undecided is Keep && refused is Keep); // checks conflict_recovery_rule with command_admission_client::a_lost_answer_is_uncertain in command_service_rules::a_lost_answer_is_uncertain
    }

    pub fn a_conflict_returns_only_ended_commands(state: WorkState) {
        let lost = recovered_receipt(Recovery::Uncertain, state);
        let ended = recovered_receipt(Recovery::Stale, WorkState::Ended);
        let queued = recovered_receipt(Recovery::Stale, WorkState::Queued);
        let running = recovered_receipt(Recovery::Stale, WorkState::Running);
        let kept = recovered_receipt(Recovery::Keep, state);
        assert(lost && ended && !queued && !running && !kept); // checks recovered_receipt_rule with command_admission_client::a_conflict_returns_only_ended_commands in command_service_rules::a_conflict_returns_only_ended_commands
    }

    pub fn an_owner_is_a_kind_and_a_subject(subject: &str, person: bool) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = same_owner(Owner { person, subject }, Owner { person, subject });
        let kind = same_owner(Owner { person: true, subject }, Owner { person: false, subject });
        let other = same_owner(Owner { person, subject: "a" }, Owner { person, subject: "b" });
        assert(same && !kind && !other); // checks same_owner_rule with command_admission_client::an_owner_is_a_kind_and_a_subject in command_service_rules::an_owner_is_a_kind_and_a_subject
    }

    pub fn authority<'a>(id: &'a str, principal: Option<&'a str>) -> (value: Authority<'a>)
        ensures value == (Authority { id, policy_revision: 3, grant_revision: Some(5), replay_principal: principal }),
    {
        Authority { id, policy_revision: 3, grant_revision: Some(5), replay_principal: principal }
    }

    pub fn an_authority_is_four_values(id: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let held = authority(id, Some("a"));
        let same = same_authority(held, held);
        let other_id = same_authority(authority("a", None), authority("b", None));
        let policy = same_authority(held, Authority { policy_revision: 4, ..held });
        let grant = same_authority(held, Authority { grant_revision: None, ..held });
        let later_grant = same_authority(held, Authority { grant_revision: Some(6), ..held });
        let principal = same_authority(held, authority(id, Some("b")));
        let unnamed = same_authority(held, authority(id, None));
        assert(same && !other_id && !policy && !grant && !later_grant && !principal && !unnamed); // checks same_authority_rule with command_admission_client::an_authority_is_four_values in command_service_rules::an_authority_is_four_values
    }

    pub fn a_policy_belongs_to_one_sandbox(sandbox: &str, created: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let held = Policy { sandbox, sandbox_created_at: created, revision: 2 };
        let same = same_policy(held, held);
        let moved = same_policy(held, Policy { revision: 3, ..held });
        let other = same_policy(Policy { sandbox: "a", ..held }, Policy { sandbox: "b", ..held });
        let again = same_policy(Policy { sandbox_created_at: "a", ..held }, Policy { sandbox_created_at: "b", ..held });
        assert(same && !moved && !other && !again); // checks same_policy_rule with command_admission_client::a_policy_belongs_to_one_sandbox in command_service_rules::a_policy_belongs_to_one_sandbox
    }

    pub fn a_changed_scope_is_named_first(text: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let owner = Owner { person: true, subject: text };
        let held = Observation { scope: "a", owner, authority: authority(text, None), policy: Policy { sandbox: text, sandbox_created_at: text, revision: 2 } };
        let other_policy = Policy { revision: 3, ..held.policy };
        let other_authority = Authority { policy_revision: 4, ..held.authority };
        let same = changed_observation(held, held);
        let scope = changed_observation(held, Observation { scope: "b", authority: other_authority, policy: other_policy, ..held });
        let owned = changed_observation(held, Observation { owner: Owner { person: false, ..owner }, ..held });
        let authorized = changed_observation(held, Observation { authority: other_authority, policy: other_policy, ..held });
        let policy = changed_observation(held, Observation { policy: other_policy, ..held });
        assert(same is None && scope == Some(RefreshRefusal::Scope) && owned == Some(RefreshRefusal::Scope) && authorized == Some(RefreshRefusal::Authorization) && policy == Some(RefreshRefusal::Policy)); // checks changed_observation_rule with command_admission_client::a_changed_scope_is_named_first in command_service_rules::a_changed_scope_is_named_first
    }

    pub fn one_changed_field_refuses_the_target() {
        let none = changed_target(0);
        let one = changed_target(1);
        let many = changed_target(9);
        assert(none is None && one == Some(RefreshRefusal::Target) && many == Some(RefreshRefusal::Target)); // checks changed_target_rule with command_admission_client::one_changed_field_refuses_the_target in command_service_rules::one_changed_field_refuses_the_target
    }

    pub fn a_changed_scope_never_recovers(revision: u64) {
        let same = refresh_decision(None, Some(revision));
        let target = refresh_decision(Some(RefreshRefusal::Target), None);
        let bound = refresh_decision(Some(RefreshRefusal::Target), Some(revision));
        let scope = refresh_decision(Some(RefreshRefusal::Scope), None);
        assert(same is Retry && target is RecoverTerminal && bound is Conflict && scope is Conflict); // checks refresh_decision_rule with command_admission_client::a_changed_scope_never_recovers in command_service_rules::a_changed_scope_never_recovers
    }

    pub fn the_direct_path_needs_one_transaction(needs_credit: bool) {
        let full = direct_supported(needs_credit, true, true);
        let claim = direct_supported(false, false, true);
        let access = direct_supported(false, true, false);
        assert(full == !needs_credit && !claim && !access); // checks direct_supported_rule with command_admission_client::the_direct_path_needs_one_transaction in command_service_rules::the_direct_path_needs_one_transaction
    }

    pub fn the_direct_path_is_for_the_subject_itself(subject: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = Direct { work: Work::Message, answered_by_person: false, expected_revision: None, requested_model: None, may_use_sandboxes: true, credential: Credential::Retained, caller: Caller::Human, actor: Some(subject), subject, credential_left: None };
        let plain = direct_caller(own);
        let client = direct_caller(Direct { caller: Caller::Api, credential_left: Some(1), ..own });
        let answer = direct_caller(Direct { work: Work::Answer(Decision::Allow), ..own });
        let person = direct_caller(Direct { work: Work::Answer(Decision::Deny), answered_by_person: true, ..own });
        let pinned = direct_caller(Direct { expected_revision: Some(4), ..own });
        let model = direct_caller(Direct { requested_model: Some(subject), ..own });
        let forbidden = direct_caller(Direct { may_use_sandboxes: false, ..own });
        let bound = direct_caller(Direct { credential: Credential::Binding, ..own });
        let read_only = direct_caller(Direct { credential: Credential::RequestBoundRead, ..own });
        let delegated = direct_caller(Direct { caller: Caller::DelegatedApi, ..own });
        let channel = direct_caller(Direct { caller: Caller::Other, ..own });
        let other = direct_caller(Direct { actor: Some("a"), subject: "b", ..own });
        let unnamed = direct_caller(Direct { actor: None, ..own });
        let ended = direct_caller(Direct { credential_left: Some(0), ..own });
        assert(plain && client && !answer && person && !pinned && !model && !forbidden && !bound && !read_only && !delegated && !channel && !other && !unnamed && !ended); // checks direct_caller_rule with command_admission_client::the_direct_path_is_for_the_subject_itself in command_service_rules::the_direct_path_is_for_the_subject_itself
    }

    pub fn a_direct_command_keeps_its_key(key: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let plain = direct_command(key, key, false, false, Predecessor::Absent);
        let other = direct_command("a", "b", false, false, Predecessor::Absent);
        let paid = direct_command(key, key, true, false, Predecessor::Absent);
        let consent = direct_command(key, key, false, true, Predecessor::Absent);
        let follows = direct_command(key, key, false, false, Predecessor::Turn);
        let unread = direct_command(key, key, false, false, Predecessor::Refused);
        assert(plain && !other && !paid && !consent && !follows && !unread); // checks direct_command_rule with command_admission_client::a_direct_command_keeps_its_key in command_service_rules::a_direct_command_keeps_its_key
    }

    pub fn the_store_returns_the_named_command(id: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let same = own_command(id, id);
        let other = own_command("a", "b");
        assert(same && !other); // checks own_command_rule with command_admission_client::the_store_returns_the_named_command in command_service_rules::the_store_returns_the_named_command
    }

    pub fn a_repeated_stop_wakes_nobody(id: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let created = new_stop(Work::Interrupt, id, id);
        let repeated = new_stop(Work::Interrupt, "a", "b");
        let message = new_stop(Work::Message, id, id);
        let steer = new_stop(Work::Steer, id, id);
        assert(created && !repeated && !message && !steer); // checks new_stop_rule with command_admission_client::a_repeated_stop_wakes_nobody in command_service_rules::a_repeated_stop_wakes_nobody
    }

    pub fn only_the_ready_owner_wakes(current: bool) {
        let ready = wakes_worker(true, current);
        let draining = wakes_worker(false, true);
        assert(ready == current && !draining); // checks wakes_worker_rule with command_admission_client::only_the_ready_owner_wakes in command_service_rules::only_the_ready_owner_wakes
    }
}
