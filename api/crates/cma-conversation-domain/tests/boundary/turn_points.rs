use cma_conversation_domain::turn_points::{
    matches_prewrite_point, matches_turn_end, matches_turn_point, matches_usage_point,
    TurnEndPoint, UsagePoint,
};

#[test]
fn certified_rows_name_their_turn() {
    assert!(matches_turn_point(5, Some(5), true));
    assert!(!matches_turn_point(5, Some(6), true));
    assert!(!matches_turn_point(5, Some(5), false));
    assert!(!matches_turn_point(5, None, true));
}

#[test]
fn usage_rows_report_the_certified_tokens() {
    let last = UsagePoint::Final {
        input: 3,
        output: 4,
    };
    let update = |turn| UsagePoint::Update {
        turn,
        input: 3,
        output: 4,
    };
    assert!(matches_usage_point(5, last, Some((3, 4))));
    assert!(matches_usage_point(5, update(Some(5)), Some((3, 4))));
    for certified in [None, Some((4, 4)), Some((3, 5)), Some((4, 3))] {
        assert!(!matches_usage_point(5, last, certified));
        assert!(!matches_usage_point(5, update(Some(5)), certified));
    }
    for row in [update(Some(6)), update(None), UsagePoint::Other] {
        assert!(!matches_usage_point(5, row, Some((3, 4))));
        assert!(matches_usage_point(5, row, None));
    }
}

#[test]
fn terminal_rows_repeat_the_certified_end() {
    let completed = TurnEndPoint::Completed { turn: 5 };
    assert!(matches_turn_end(5, completed, true, true));
    assert!(!matches_turn_end(5, completed, false, true));
    assert!(!matches_turn_end(5, completed, true, false));
    assert!(!matches_turn_end(6, completed, true, true));

    for row in [
        |turn, certified| TurnEndPoint::Failed { turn, certified },
        |turn, certified| TurnEndPoint::Interrupted { turn, certified },
    ] {
        assert!(matches_turn_end(5, row(5, true), false, true));
        assert!(!matches_turn_end(5, row(5, false), false, true));
        assert!(!matches_turn_end(5, row(6, true), false, true));
        assert!(!matches_turn_end(5, row(5, true), true, true));
        assert!(!matches_turn_end(5, row(5, true), false, false));
    }
    assert!(!matches_turn_end(5, TurnEndPoint::Other, true, true));
    assert!(!matches_turn_end(5, TurnEndPoint::Other, false, true));
}

#[test]
fn a_failure_before_the_write_is_adjacent_to_its_turn() {
    assert!(matches_prewrite_point(5, Some(4), true));
    assert!(matches_prewrite_point(1, Some(0), true));
    assert!(!matches_prewrite_point(5, Some(3), true));
    assert!(!matches_prewrite_point(5, Some(5), true));
    assert!(!matches_prewrite_point(5, Some(4), false));
    assert!(!matches_prewrite_point(5, None, true));
    assert!(!matches_prewrite_point(0, Some(u64::MAX), true));
}
