use cma_conversation_domain::capacity_settlement::{
    capacity_settlement, settles_full_log, smaller_settlement, CapacitySettlement, FullLogTurn,
};

#[test]
fn only_a_running_turn_ends_because_of_a_full_log() {
    for bits in 0..64u8 {
        let [running, failed, stopping, cleaning, settled, output_current] =
            [1, 2, 4, 8, 16, 32].map(|bit| bits & bit != 0);
        let turn = FullLogTurn {
            running,
            failed,
            stopping,
            cleaning,
            settled,
            output_current,
        };
        assert_eq!(settles_full_log(turn, 1), bits == 1 | 16 | 32);
        assert!(!settles_full_log(turn, 0));
    }
}

#[test]
fn a_whole_original_end_is_kept() {
    use CapacitySettlement::{Failure, Native, Private};
    assert_eq!(capacity_settlement(Native, 64, 64, true, 1), Native);
    for (rows, closed, terminals) in [(65, true, 1), (64, false, 1), (64, true, 0), (64, true, 2)] {
        assert_eq!(
            capacity_settlement(Native, rows, 64, closed, terminals),
            Failure
        );
    }
    for requested in [Failure, Private] {
        for closed in [false, true] {
            assert_eq!(capacity_settlement(requested, 1, 64, closed, 1), requested);
        }
    }
}

#[test]
fn a_refused_end_becomes_smaller_until_nothing_remains() {
    use CapacitySettlement::{Failure, Native, Private};
    for output in [false, true] {
        assert_eq!(smaller_settlement(Native, output), Some(Failure));
        assert_eq!(
            smaller_settlement(Failure, output),
            output.then_some(Private)
        );
        assert_eq!(smaller_settlement(Private, output), None);
    }
}
