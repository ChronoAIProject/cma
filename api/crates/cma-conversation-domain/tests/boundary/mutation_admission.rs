use cma_conversation_domain::mutation_admission::{
    admit_under_parent, admits_new_input, interrupt_outlived_turn, valid_mutation_proofs,
    AdmittingParent, InputMarks, MutationProofs, ParentRefusal,
};

#[test]
fn a_change_carries_one_matching_proof() {
    for bits in 0..64u8 {
        let [settings, execution, trigger, claim, guard, admission] =
            [1, 2, 4, 8, 16, 32].map(|bit| bits & bit != 0);
        let proofs = MutationProofs {
            settings,
            execution,
            trigger,
            claim,
            guard,
        };
        let expected = match (settings, execution, trigger) {
            (false, false, false) => true,
            (true, false, false) => admission && guard && !claim,
            (false, true, false) | (false, false, true) => admission && guard && claim,
            _ => false,
        };
        assert_eq!(valid_mutation_proofs(proofs, admission), expected);
    }
}

#[test]
fn only_new_input_needs_admission() {
    let held = InputMarks {
        operation: Some(4),
        attempt: Some((1, 0)),
    };
    let none = InputMarks {
        operation: None,
        attempt: None,
    };
    for (before, after, expected) in [
        (held, held, false),
        (held, none, false),
        (none, none, false),
        (none, held, true),
        (
            held,
            InputMarks {
                operation: Some(6),
                ..held
            },
            true,
        ),
        (
            held,
            InputMarks {
                attempt: Some((2, 0)),
                ..held
            },
            true,
        ),
        (
            held,
            InputMarks {
                attempt: Some((1, 1)),
                ..held
            },
            true,
        ),
    ] {
        assert_eq!(admits_new_input(false, false, before, after), expected);
        assert!(admits_new_input(true, false, before, after));
        assert!(admits_new_input(false, true, before, after));
    }
}

#[test]
fn an_interrupt_retires_after_its_turn() {
    assert!(interrupt_outlived_turn(true, true, false, None, Some(3), 3));
    assert!(!interrupt_outlived_turn(
        false,
        true,
        false,
        None,
        Some(3),
        3
    ));
    assert!(!interrupt_outlived_turn(
        true,
        false,
        false,
        None,
        Some(3),
        3
    ));
    assert!(!interrupt_outlived_turn(true, true, true, None, Some(3), 3));
    assert!(!interrupt_outlived_turn(
        true,
        true,
        false,
        Some(4),
        Some(3),
        3
    ));
    for generation in [None, Some(2), Some(4)] {
        assert!(!interrupt_outlived_turn(
            true, true, false, None, generation, 3
        ));
    }
}

#[test]
fn the_parent_admits_input_in_a_working_phase() {
    let active = AdmittingParent {
        same_parent: true,
        capturing: false,
        unchanged: true,
        active: true,
        transitional: false,
    };
    let paused = AdmittingParent {
        active: false,
        transitional: true,
        ..active
    };
    let stopped = AdmittingParent {
        active: false,
        ..active
    };
    let conflict = Err(ParentRefusal::Conflict);
    for (input, recovery, claimed) in [
        (true, false, false),
        (true, false, true),
        (false, true, false),
        (true, true, true),
    ] {
        assert_eq!(admit_under_parent(input, recovery, claimed, active), Ok(()));
        let waits = if claimed || recovery {
            conflict
        } else {
            Ok(())
        };
        assert_eq!(admit_under_parent(input, recovery, claimed, paused), waits);
        assert_eq!(
            admit_under_parent(input, recovery, claimed, stopped),
            conflict
        );
        for parent in [active, paused, stopped] {
            let changed = AdmittingParent {
                unchanged: false,
                ..parent
            };
            assert_eq!(
                admit_under_parent(input, recovery, claimed, changed),
                conflict
            );
            let capturing = AdmittingParent {
                capturing: true,
                ..changed
            };
            assert_eq!(
                admit_under_parent(input, recovery, claimed, capturing),
                Err(ParentRefusal::CheckpointInProgress)
            );
            let foreign = AdmittingParent {
                same_parent: false,
                ..capturing
            };
            assert_eq!(
                admit_under_parent(input, recovery, claimed, foreign),
                conflict
            );
        }
    }
    for claimed in [false, true] {
        assert_eq!(admit_under_parent(false, false, claimed, active), conflict);
    }
}
