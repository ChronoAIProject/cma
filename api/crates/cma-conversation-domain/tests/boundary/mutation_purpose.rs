use cma_conversation_domain::capacity_settlement::CapacitySettlement;
use cma_conversation_domain::delivery_evidence::DeliveryStage;
use cma_conversation_domain::mutation_purpose::{
    deadline_refuses_mutation, held_output_may_settle, keeps_private_output,
    mutation_admits_context, mutation_answers_approval, mutation_needs_admission,
    mutation_retires_interrupt, replayed_message_is_same, settled_status_is_exact,
    valid_work_change, HeldOutput, LoggedDelivery,
};

const STAGES: [DeliveryStage; 6] = [
    DeliveryStage::Fenced,
    DeliveryStage::Written,
    DeliveryStage::Observed,
    DeliveryStage::NotWritten,
    DeliveryStage::Uncertain,
    DeliveryStage::RuntimeLost,
];

fn flags<const N: usize>() -> impl Iterator<Item = [bool; N]> {
    (0..1u32 << N).map(|bits| std::array::from_fn(|index| bits & (1 << index) != 0))
}

#[test]
fn only_a_caller_answers_an_approval() {
    assert!(mutation_answers_approval(true, true));
    assert!(!mutation_answers_approval(false, true));
    assert!(!mutation_answers_approval(true, false));
    assert!(!mutation_answers_approval(false, false));
}

#[test]
fn a_context_refresh_is_admitted_before_it_is_sent() {
    for stage in STAGES {
        let fenced = stage == DeliveryStage::Fenced;
        assert_eq!(mutation_admits_context(true, true, stage), fenced);
        assert!(!mutation_admits_context(false, true, stage));
        assert!(!mutation_admits_context(true, false, stage));
    }
}

#[test]
fn one_row_retires_its_own_interrupt() {
    for stage in STAGES {
        for [ended, interrupt, same] in flags() {
            let logged = LoggedDelivery {
                operation: if same { 4 } else { 5 },
                interrupt,
                stage,
            };
            let lost = stage == DeliveryStage::RuntimeLost;
            assert_eq!(
                mutation_retires_interrupt(ended, 4, Some(logged)),
                ended && interrupt && same && lost
            );
        }
    }
    assert!(!mutation_retires_interrupt(true, 4, None));
}

#[test]
fn an_expired_deadline_admits_only_evidence() {
    for [input, changed] in flags() {
        assert!(!deadline_refuses_mutation(false, input, changed));
    }
    assert!(!deadline_refuses_mutation(true, false, false));
    assert!(deadline_refuses_mutation(true, true, false));
    assert!(deadline_refuses_mutation(true, false, true));
}

#[test]
fn only_an_installation_changes_work() {
    for [active, logged] in flags() {
        assert!(valid_work_change(false, false, active, logged));
        assert!(!valid_work_change(true, false, active, logged));
        for changed in [false, true] {
            assert_eq!(
                valid_work_change(changed, true, active, logged),
                active && logged
            );
        }
    }
}

#[test]
fn evidence_needs_no_admission() {
    for [installs, renames, input] in flags() {
        assert_eq!(
            mutation_needs_admission(installs, renames, input),
            [installs, renames, input] != [false; 3]
        );
    }
}

#[test]
fn output_without_room_is_kept() {
    assert!(keeps_private_output(CapacitySettlement::Private, true));
    assert!(!keeps_private_output(CapacitySettlement::Private, false));
    for settlement in [CapacitySettlement::Native, CapacitySettlement::Failure] {
        assert!(!keeps_private_output(settlement, true));
    }
}

#[test]
fn stale_output_ends_no_turn() {
    assert!(held_output_may_settle(None));
    for [current, empty] in flags() {
        let settles = held_output_may_settle(Some(HeldOutput { current, empty }));
        assert_eq!(settles, [current, empty] != [false; 2]);
    }
}

#[test]
fn a_settled_turn_ends_ready() {
    for [from_current, to_ready] in flags() {
        assert_eq!(
            settled_status_is_exact(from_current, to_ready),
            [from_current, to_ready] == [true; 2]
        );
    }
}

#[test]
fn a_repeat_returns_its_own_message() {
    for [follows, same_key, same_agent] in flags() {
        assert_eq!(
            replayed_message_is_same(follows, same_key, same_agent),
            [follows, same_key, same_agent] == [true; 3]
        );
    }
}
