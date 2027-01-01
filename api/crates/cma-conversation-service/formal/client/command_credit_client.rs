use cma_conversation_service::agent_command_service::admission_rules::{Decision, Owner, StoreEnd, Work};
use cma_conversation_service::agent_command_service::credit_rules::{
    billable_command, final_fence, hold_refused, keeps_outer_answer, personal_command, reservation_route, Paid, Route, Saved,
};
use vstd::prelude::*;

verus! {
    pub fn a_stop_costs_nothing() {
        let message = billable_command(Work::Message);
        let steer = billable_command(Work::Steer);
        let allowed = billable_command(Work::Answer(Decision::Allow));
        let denied = billable_command(Work::Answer(Decision::Deny));
        let aborted = billable_command(Work::Answer(Decision::Abort));
        let stop = billable_command(Work::Interrupt);
        assert(message && steer && allowed && denied && !aborted && !stop); // checks billable_command_rule with command_credit_client::a_stop_costs_nothing in command_service_rules::a_stop_costs_nothing
    }

    pub fn a_hold_stays_with_the_command_it_pays_for(command: &str, response: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let held = Some(Paid { command, response });
        let same = hold_refused(StoreEnd::Existing, held, Some(Saved { command, response: Some(response) }));
        let other = hold_refused(StoreEnd::Existing, Some(Paid { command: "a", response }), Some(Saved { command: "b", response: Some(response) }));
        let answer = hold_refused(StoreEnd::Existing, Some(Paid { command, response: "a" }), Some(Saved { command, response: Some("b") }));
        let silent = hold_refused(StoreEnd::Existing, held, Some(Saved { command, response: None }));
        let unnamed = hold_refused(StoreEnd::Existing, None, Some(Saved { command, response: Some(response) }));
        let created = hold_refused(StoreEnd::Created, held, None);
        let uncertain = hold_refused(StoreEnd::Unavailable, held, None);
        let undecided = hold_refused(StoreEnd::Undecided, held, None);
        let aborted = hold_refused(StoreEnd::KnownAborted, held, None);
        let conflict = hold_refused(StoreEnd::Conflict, held, None);
        let refused = hold_refused(StoreEnd::Refused, held, None);
        assert(!same && other && answer && silent && unnamed && !created && !uncertain && !undecided && aborted && conflict && refused); // checks hold_refused_rule with command_credit_client::a_hold_stays_with_the_command_it_pays_for in command_service_rules::a_hold_stays_with_the_command_it_pays_for
    }

    pub fn a_grant_comes_before_a_fence(append: bool) {
        let launch = reservation_route(true, Some(4), append);
        let fenced = reservation_route(false, Some(4), append);
        let behind = reservation_route(false, None, true);
        let plain = reservation_route(false, None, false);
        assert(launch is Launch && fenced == Route::Fenced(4) && behind is Append && plain is Ordinary); // checks reservation_route_rule with command_credit_client::a_grant_comes_before_a_fence in command_service_rules::a_grant_comes_before_a_fence
    }

    pub fn only_a_created_command_keeps_the_answer() {
        let created = keeps_outer_answer(Some(StoreEnd::Created));
        let existing = keeps_outer_answer(Some(StoreEnd::Existing));
        let lost = keeps_outer_answer(Some(StoreEnd::Unavailable));
        let unauthorized = keeps_outer_answer(None);
        assert(created && !existing && !lost && !unauthorized); // checks keeps_outer_answer_rule with command_credit_client::only_a_created_command_keeps_the_answer in command_service_rules::only_a_created_command_keeps_the_answer
    }

    pub fn only_a_sealed_personal_command_skips_the_fence(needs_money: bool) {
        let sealed = final_fence(needs_money, Some(StoreEnd::Created), true, true);
        let existing = final_fence(false, Some(StoreEnd::Existing), true, true);
        let unauthorized = final_fence(false, None, true, true);
        let unsealed = final_fence(false, Some(StoreEnd::Created), false, true);
        let shared = final_fence(false, Some(StoreEnd::Created), true, false);
        assert(sealed == needs_money && existing && unauthorized && unsealed && shared); // checks final_fence_rule with command_credit_client::only_a_sealed_personal_command_skips_the_fence in command_service_rules::only_a_sealed_personal_command_skips_the_fence
    }

    pub fn a_personal_command_belongs_to_its_caller(subject: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let own = Some(Owner { person: true, subject });
        let plain = personal_command(false, false, true, own, subject);
        let bound = personal_command(true, false, true, own, subject);
        let ending = personal_command(false, true, true, own, subject);
        let forbidden = personal_command(false, false, false, own, subject);
        let organization = personal_command(false, false, true, Some(Owner { person: false, subject }), subject);
        let other = personal_command(false, false, true, Some(Owner { person: true, subject: "a" }), "b");
        let unknown = personal_command(false, false, true, None, subject);
        assert(plain && !bound && !ending && !forbidden && !organization && !other && !unknown); // checks personal_command_rule with command_credit_client::a_personal_command_belongs_to_its_caller in command_service_rules::a_personal_command_belongs_to_its_caller
    }
}
