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

#[test]
fn retained_interrupt_requires_exact_person_turn_and_policy() {
    let payer = SubjectId::new("payer");
    let person = ResourceOwner::Person {
        subject: payer.clone(),
    };
    let organization = ResourceOwner::Organization {
        subject: payer.clone(),
    };
    let other = ResourceOwner::Person {
        subject: SubjectId::new("other"),
    };
    let matches = |id, agent, turn, owner, scope_owner, revision| {
        credit_interrupt_admission_matches(
            InterruptCommand {
                id,
                agent,
                turn,
                owner,
            },
            InterruptReservation {
                command: "command",
                agent: "agent",
                turn: 6,
                payer: &payer,
                policy_revision: 4,
            },
            InterruptPolicy {
                owner: scope_owner,
                revision,
            },
        )
    };
    assert!(matches("command", "agent", Some(6), &person, &person, 4));
    assert!(!matches("other", "agent", Some(6), &person, &person, 4));
    assert!(!matches("command", "other", Some(6), &person, &person, 4));
    assert!(!matches("command", "agent", Some(7), &person, &person, 4));
    assert!(!matches("command", "agent", None, &person, &person, 4));
    assert!(!matches("command", "agent", Some(6), &other, &person, 4));
    assert!(!matches("command", "agent", Some(6), &person, &other, 4));
    assert!(!matches(
        "command",
        "agent",
        Some(6),
        &person,
        &organization,
        4
    ));
    assert!(!matches("command", "agent", Some(6), &person, &person, 5));
}

#[test]
fn original_queue_deadline_excludes_equality_and_missing_time() {
    assert!(credit_interrupt_queue_open(Some(41), Some(42)));
    assert!(!credit_interrupt_queue_open(Some(42), Some(42)));
    assert!(!credit_interrupt_queue_open(Some(43), Some(42)));
    assert!(!credit_interrupt_queue_open(Some(41), None));
    assert!(!credit_interrupt_queue_open(None, Some(42)));
}

#[test]
fn standing_lookup_requires_operator_or_own_grant() {
    let owner = SubjectId::new("owner");
    let other = SubjectId::new("other");
    assert!(credit_preflight_allowed(&other, &owner, true, false));
    assert!(credit_preflight_allowed(&owner, &owner, false, true));
    assert!(!credit_preflight_allowed(&owner, &owner, false, false));
    assert!(!credit_preflight_allowed(&other, &owner, false, true));
}

#[test]
fn execution_checks_policy_sandbox_and_agent() {
    let payer = SubjectId::new("payer");
    let person = ResourceOwner::Person {
        subject: payer.clone(),
    };
    let matches = |revision, generation, turn| {
        credit_interrupt_execution_matches(
            InterruptCommand {
                id: "command",
                agent: "agent",
                turn: Some(6),
                owner: &person,
            },
            InterruptReservation {
                command: "command",
                agent: "agent",
                turn: 6,
                payer: &payer,
                policy_revision: 4,
            },
            InterruptPolicy {
                owner: &person,
                revision,
            },
            (
                CreditPauseCoordinates {
                    payer: "payer",
                    sandbox: "sandbox",
                    created_at: "birth",
                    generation: 2,
                },
                CreditPauseSnapshot {
                    payer: "payer",
                    sandbox: "sandbox",
                    created_at: "birth",
                    status: SandboxStatus::Active,
                    retired_at: None,
                    generation: Some(generation),
                    generation_high_water: 2,
                },
            ),
            (
                CreditInterruptCoordinates {
                    payer: "payer",
                    sandbox: "sandbox",
                    agent: "agent",
                    created_at: "birth",
                    generation: 3,
                    turn: 6,
                },
                CreditInterruptSnapshot {
                    payer: "payer",
                    sandbox: "sandbox",
                    agent: "agent",
                    created_at: "birth",
                    generation: Some(3),
                    active_turn: Some(turn),
                },
            ),
        )
    };
    assert!(matches(4, 2, 6));
    assert!(!matches(5, 2, 6));
    assert!(!matches(4, 3, 6));
    assert!(!matches(4, 2, 7));
}
