use cma_conversation_domain::delivery_evidence::DeliveryStage;
use cma_conversation_domain::stale_settlement::{
    accepts_turn_seal, delivery_is_settleable, seal_proves_prompt, seal_proves_unwritten,
    stale_turn_is_settleable, StaleTurn,
};
use DeliveryStage::{Fenced, NotWritten, Observed, RuntimeLost, Uncertain, Written};

#[test]
fn only_an_identifiable_message_is_probed() {
    for held in [None, Some(Fenced), Some(Uncertain)] {
        assert!(delivery_is_settleable(Written, held));
        assert!(delivery_is_settleable(Observed, held));
        for stage in [NotWritten, Uncertain, RuntimeLost] {
            assert!(!delivery_is_settleable(stage, held));
        }
    }
    for held in [Fenced, Written, Observed] {
        assert!(delivery_is_settleable(Fenced, Some(held)));
    }
    for held in [None, Some(NotWritten), Some(Uncertain), Some(RuntimeLost)] {
        assert!(!delivery_is_settleable(Fenced, held));
    }
}

#[test]
fn every_record_names_the_stale_turn() {
    for bits in 0..=255u8 {
        let [agent_working, owned, parent_active, open_message, same_dispatch, probe, unblocked, checkpoint] =
            [1, 2, 4, 8, 16, 32, 64, 128].map(|bit| bits & bit != 0);
        let turn = StaleTurn {
            agent_working,
            owned,
            parent_active,
            open_message,
            same_dispatch,
            probe,
            blocked: !unblocked,
            checkpoint,
        };
        assert_eq!(stale_turn_is_settleable(turn), bits == 255);
    }
}

#[test]
fn a_refusal_without_text_proves_the_missing_write() {
    for bits in 0..16u8 {
        let [refused, stopped, empty, waiting] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        assert_eq!(
            seal_proves_unwritten(refused, stopped, empty, waiting),
            bits == 13
        );
    }
}

#[test]
fn a_seal_covers_the_unfinished_text() {
    for bits in 0..64u8 {
        let [unwritten, turn, output, empty, covers, dated] =
            [1, 2, 4, 8, 16, 32].map(|bit| bits & bit != 0);
        let expected = bits & 3 != 0 && output && bits & 24 != 0 && dated;
        assert_eq!(
            accepts_turn_seal(unwritten, turn, output, empty, covers, dated),
            expected
        );
    }
}

#[test]
fn a_stop_proves_only_its_own_prompt() {
    assert!(seal_proves_prompt(false, Some((4, true)), 4));
    assert!(!seal_proves_prompt(true, Some((4, true)), 4));
    assert!(!seal_proves_prompt(false, Some((5, true)), 4));
    assert!(!seal_proves_prompt(false, Some((4, false)), 4));
    assert!(!seal_proves_prompt(false, None, 4));
}
