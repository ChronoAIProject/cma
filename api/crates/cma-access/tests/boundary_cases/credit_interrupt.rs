use cma_access::credit_interrupt::{
    credit_interrupt_admission_matches, credit_interrupt_queue_open, InterruptCommand,
    InterruptPolicy, InterruptReservation,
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
