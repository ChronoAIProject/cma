use cma_access::credit_interrupt::{
    credit_interrupt_admission_matches, credit_interrupt_execution_matches,
    credit_interrupt_queue_open, credit_preflight_allowed, InterruptCommand, InterruptPolicy,
    InterruptReservation,
};
use cma_sandbox_domain::{
    owner_pause::{
        CreditInterruptCoordinates, CreditInterruptSnapshot, CreditPauseCoordinates,
        CreditPauseSnapshot,
    },
    status::SandboxStatus,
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

pub fn check_credit_preflight_permission(
    caller: &SubjectId, owner: &SubjectId, control_any: bool, use_own: bool,
) {
    let allowed = credit_preflight_allowed(caller, owner, control_any, use_own);
    assert(allowed == (control_any || (caller.0@ == owner.0@ && use_own))); // checks credit_preflight_permission with credit_interrupt_client::check_credit_preflight_permission in credit_interrupt::standing_lookup_requires_operator_or_own_grant
}

pub fn check_credit_interrupt_execution(revision: u64, generation: u64, active_turn: u64) {
    proof {
        reveal_strlit("command");
        reveal_strlit("agent");
        reveal_strlit("sandbox");
        reveal_strlit("birth");
        reveal_strlit("payer");
    }
    let payer = SubjectId("payer".to_string());
    let person = ResourceOwner::Person { subject: SubjectId("payer".to_string()) };
    let allowed = credit_interrupt_execution_matches(
        InterruptCommand { id: "command", agent: "agent", turn: Some(6), owner: &person },
        InterruptReservation { command: "command", agent: "agent", turn: 6, payer: &payer, policy_revision: 4 },
        InterruptPolicy { owner: &person, revision },
        (
            CreditPauseCoordinates { payer: "payer", sandbox: "sandbox", created_at: "birth", generation: 2 },
            CreditPauseSnapshot {
                payer: "payer", sandbox: "sandbox", created_at: "birth", status: SandboxStatus::Active,
                retired_at: None, generation: Some(generation), generation_high_water: 2,
            },
        ),
        (
            CreditInterruptCoordinates {
                payer: "payer", sandbox: "sandbox", agent: "agent", created_at: "birth",
                generation: 3, turn: 6,
            },
            CreditInterruptSnapshot {
                payer: "payer", sandbox: "sandbox", agent: "agent", created_at: "birth",
                generation: Some(3), active_turn: Some(active_turn),
            },
        ),
    );
    assert(allowed == (revision == 4 && generation == 2 && active_turn == 6)); // checks credit_interrupt_execution with credit_interrupt_client::check_credit_interrupt_execution in credit_interrupt::execution_checks_policy_sandbox_and_agent
}

}
