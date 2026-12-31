use cma_core_store::segment_response::rules::{
    read_count_next, read_counter, response_scope, ReadOutcome, ResponseAccess, ResponseScope,
};

#[test]
fn only_a_capture_or_a_permitted_binding_may_advance() {
    for turn in [None, Some(4)] {
        assert_eq!(
            response_scope(ResponseAccess::Exact { turn }),
            ResponseScope {
                turn,
                allow_advance: false
            }
        );
        assert_eq!(
            response_scope(ResponseAccess::Capture { turn }),
            ResponseScope {
                turn,
                allow_advance: true
            }
        );
    }
    for allow_advance in [false, true] {
        assert_eq!(
            response_scope(ResponseAccess::Bound {
                turn: 7,
                allow_advance
            }),
            ResponseScope {
                turn: Some(7),
                allow_advance
            }
        );
    }
}

#[test]
fn each_read_outcome_keeps_its_slot_and_label() {
    let counters = [
        ReadOutcome::Bounded,
        ReadOutcome::Untrusted,
        ReadOutcome::Budget,
        ReadOutcome::Model,
        ReadOutcome::Failed,
    ]
    .map(read_counter)
    .map(|counter| (counter.slot, counter.outcome));
    assert_eq!(
        counters,
        [
            (0, "bounded"),
            (1, "legacy_untrusted"),
            (2, "legacy_budget"),
            (3, "legacy_model"),
            (4, "failed"),
        ]
    );
}

#[test]
fn a_full_read_counter_keeps_its_last_value() {
    assert_eq!(read_count_next(0), 1);
    assert_eq!(read_count_next(u64::MAX - 1), u64::MAX);
    assert_eq!(read_count_next(u64::MAX), u64::MAX);
}
