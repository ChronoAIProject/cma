use cma_access::credit_interrupt::{
    credit_interrupt_admission_matches, credit_interrupt_queue_open, InterruptCommand,
    InterruptPolicy, InterruptReservation,
};
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::prelude::*;

verus! {

pub fn check_credit_interrupt_admission(payer: &SubjectId, revision: u64) {
    proof {
        reveal_strlit("command");
        reveal_strlit("agent");
    }
    let person = ResourceOwner::Person { subject: SubjectId(payer.as_str().to_string()) };
    let command = InterruptCommand {
        id: "command", agent: "agent", turn: Some(6), owner: &person,
    };
    let reservation = InterruptReservation {
        command: "command", agent: "agent", turn: 6, payer, policy_revision: 4,
    };
    let scope = InterruptPolicy { owner: &person, revision };
    let admitted = credit_interrupt_admission_matches(command, reservation, scope);
    assert(admitted == (revision == 4)); // checks credit_interrupt_admission with credit_interrupt_client::check_credit_interrupt_admission in credit_interrupt::retained_interrupt_requires_exact_person_turn_and_policy
}

pub fn check_credit_interrupt_queue_window(now: u64, deadline: u64) {
    let before = credit_interrupt_queue_open(Some(41), Some(42));
    let at_limit = credit_interrupt_queue_open(Some(42), Some(42));
    assert(before && !at_limit); // checks credit_interrupt_queue_window with credit_interrupt_client::check_credit_interrupt_queue_window in credit_interrupt::original_queue_deadline_excludes_equality_and_missing_time
    let current = credit_interrupt_queue_open(Some(now), Some(deadline));
    assert(current == (now < deadline));
    let missing = credit_interrupt_queue_open(None, Some(deadline));
    assert(!missing);
}

}
