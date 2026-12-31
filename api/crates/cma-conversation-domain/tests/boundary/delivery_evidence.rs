use cma_conversation_domain::delivery_evidence::{
    delivery_effect, delivery_may_become, dispatch_runtime_is_lost, evident_turn,
    expired_interrupt_ended, interrupt_missed_turn, outcome_step, proves_missed_interrupt,
    releases_command_lease, source_was_deferred, valid_evident_fence, DeliveryEffect,
    DeliveryStage, EndedInterrupt, EvidentOutcome, OutcomeStep,
};
use DeliveryStage::{Fenced, NotWritten, Observed, RuntimeLost, Uncertain, Written};

const STAGES: [DeliveryStage; 6] = [
    Fenced,
    Written,
    Observed,
    NotWritten,
    Uncertain,
    RuntimeLost,
];

#[test]
fn a_turn_row_names_its_position_and_command() {
    assert_eq!(evident_turn(4, 4, 4, true, true), Some(true));
    assert_eq!(evident_turn(4, 4, 4, false, false), Some(true));
    assert_eq!(evident_turn(5, 5, 4, true, false), Some(false));
    assert_eq!(evident_turn(5, 4, 4, true, true), None);
    assert_eq!(evident_turn(4, 4, 4, true, false), None);
}

#[test]
fn a_control_is_fenced_inside_its_turn() {
    assert!(valid_evident_fence(true, true, true, None, 4));
    assert!(valid_evident_fence(true, true, false, Some(4), 4));
    assert!(!valid_evident_fence(true, true, false, None, 4));
    assert!(!valid_evident_fence(true, true, false, Some(5), 4));
    assert!(!valid_evident_fence(false, true, true, Some(4), 4));
    assert!(!valid_evident_fence(true, false, true, Some(4), 4));
}

#[test]
fn a_settled_delivery_does_not_change() {
    let allowed = [
        (Fenced, Written),
        (Fenced, Observed),
        (Fenced, NotWritten),
        (Fenced, Uncertain),
        (Fenced, RuntimeLost),
        (Uncertain, Written),
        (Uncertain, Observed),
        (Uncertain, NotWritten),
        (Uncertain, RuntimeLost),
        (Written, Observed),
    ];
    for from in STAGES {
        for to in STAGES {
            let expected = from == to || allowed.contains(&(from, to));
            assert_eq!(delivery_may_become(from, to), expected, "{from:?} {to:?}");
        }
    }
}

#[test]
fn each_stage_has_one_effect() {
    for bits in 0..8u8 {
        let [message, open_first, approvals] = [1, 2, 4].map(|bit| bits & bit != 0);
        let effect = |stage| delivery_effect(stage, message, open_first, approvals);
        let arrived = match (message, open_first, approvals) {
            (false, _, _) => DeliveryEffect::Completes,
            (true, true, false) => DeliveryEffect::Resumes,
            _ => DeliveryEffect::Nothing,
        };
        let uncertain = if open_first {
            DeliveryEffect::WaitsForAction
        } else {
            DeliveryEffect::Nothing
        };
        assert_eq!(effect(Fenced), DeliveryEffect::Nothing);
        assert_eq!(effect(Written), arrived);
        assert_eq!(effect(Observed), arrived);
        assert_eq!(effect(NotWritten), DeliveryEffect::Fails);
        assert_eq!(effect(RuntimeLost), DeliveryEffect::Fails);
        assert_eq!(effect(Uncertain), uncertain);
    }
}

#[test]
fn a_lost_runtime_outweighs_a_cancellation() {
    use EvidentOutcome::{Cancelled, Completed, Failed, Open};
    for lost in [false, true] {
        for next in [Open, Completed, Failed, Cancelled] {
            assert_eq!(outcome_step(Open, false, next, lost), OutcomeStep::Take);
            assert_eq!(outcome_step(next, lost, next, lost), OutcomeStep::Take);
        }
        let kept = outcome_step(Failed, lost, Cancelled, false);
        let taken = outcome_step(Cancelled, false, Failed, lost);
        let [expected_kept, expected_taken] = if lost {
            [OutcomeStep::Keep, OutcomeStep::Take]
        } else {
            [OutcomeStep::Refuse, OutcomeStep::Refuse]
        };
        assert_eq!([kept, taken], [expected_kept, expected_taken]);
        for (held, next) in [
            (Completed, Failed),
            (Completed, Cancelled),
            (Failed, Completed),
            (Cancelled, Completed),
            (Cancelled, Open),
        ] {
            assert_eq!(outcome_step(held, lost, next, lost), OutcomeStep::Refuse);
        }
    }
}

#[test]
fn an_interrupt_misses_only_its_own_turn() {
    for stage in STAGES {
        let expected = matches!(stage, Written | Fenced | Uncertain);
        assert_eq!(interrupt_missed_turn(true, 4, 4, Some(4), stage), expected);
        assert!(!interrupt_missed_turn(false, 4, 4, Some(4), stage));
        assert!(!interrupt_missed_turn(true, 5, 4, Some(5), stage));
        assert!(!interrupt_missed_turn(true, 4, 4, Some(5), stage));
        assert!(!interrupt_missed_turn(true, 4, 4, None, stage));
    }
}

#[test]
fn a_deferral_follows_the_missing_write() {
    let marker = Some((4, true));
    assert!(source_was_deferred(true, NotWritten, marker, 5, true));
    assert!(!source_was_deferred(false, NotWritten, marker, 5, true));
    assert!(!source_was_deferred(true, Written, marker, 5, true));
    assert!(!source_was_deferred(true, NotWritten, marker, 6, true));
    assert!(!source_was_deferred(true, NotWritten, marker, 5, false));
    assert!(!source_was_deferred(true, NotWritten, None, 5, true));
    let moved = Some((4, false));
    assert!(!source_was_deferred(true, NotWritten, moved, 5, true));
    let last = Some((u64::MAX, true));
    assert!(!source_was_deferred(true, NotWritten, last, 0, true));
}

#[test]
fn a_written_interrupt_after_its_turn_has_missed() {
    assert!(proves_missed_interrupt(true, Written, None, 4, true));
    assert!(proves_missed_interrupt(true, Written, Some(5), 4, true));
    assert!(!proves_missed_interrupt(true, Written, Some(4), 4, true));
    assert!(!proves_missed_interrupt(false, Written, None, 4, true));
    assert!(!proves_missed_interrupt(true, Written, None, 4, false));
    for stage in [Fenced, Observed, NotWritten, Uncertain, RuntimeLost] {
        assert!(!proves_missed_interrupt(true, stage, None, 4, true));
    }
}

#[test]
fn an_expired_interrupt_needs_every_record() {
    for bits in 0..64u8 {
        let [same_operation, command_open, same_delivery, own_lease, agent_idle, outcome_open] =
            [1, 2, 4, 8, 16, 32].map(|bit| bits & bit != 0);
        let state = EndedInterrupt {
            same_operation,
            command_open,
            same_delivery,
            own_lease,
            agent_idle,
            outcome_open,
        };
        assert_eq!(expired_interrupt_ended(state, 9, 9), bits == 63);
        assert!(!expired_interrupt_ended(state, 8, 9));
    }
}

#[test]
fn a_new_generation_loses_the_dispatch() {
    assert!(!dispatch_runtime_is_lost(true, Some(4), 4));
    assert!(dispatch_runtime_is_lost(false, Some(4), 4));
    assert!(dispatch_runtime_is_lost(true, Some(5), 4));
    assert!(dispatch_runtime_is_lost(true, None, 4));
}

#[test]
fn an_uncertain_write_keeps_its_lease() {
    for stage in STAGES {
        assert!(releases_command_lease(true, stage));
        let arrived = matches!(stage, Written | Observed);
        assert_eq!(releases_command_lease(false, stage), arrived);
    }
}
