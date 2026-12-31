use cma_conversation_domain::projected_queue::{
    queue_is_projected, queued_origin_is_open, queued_source_is_certified,
};

#[test]
fn a_turn_consumes_an_earlier_message_once() {
    assert!(queued_origin_is_open(None, false, 4));
    assert!(queued_origin_is_open(Some(3), true, 4));
    assert!(!queued_origin_is_open(Some(3), false, 4));
    assert!(!queued_origin_is_open(Some(4), true, 4));
    assert!(!queued_origin_is_open(Some(5), true, 4));
}

#[test]
fn a_queued_source_lies_inside_the_log() {
    assert!(queued_source_is_certified(1, 4, true));
    assert!(queued_source_is_certified(4, 4, true));
    assert!(!queued_source_is_certified(0, 4, true));
    assert!(!queued_source_is_certified(5, 4, true));
    assert!(!queued_source_is_certified(4, 4, false));
}

#[test]
fn the_projection_holds_the_same_queue() {
    assert!(queue_is_projected(&[], 0, 0, 0, true));
    assert!(queue_is_projected(&[1, 2, 4], 4, 3, 3, true));
    assert!(!queue_is_projected(&[1, 2, 4], 4, 3, 2, true));
    assert!(!queue_is_projected(&[1, 2, 4], 4, 2, 3, true));
    assert!(!queue_is_projected(&[1, 2, 4], 4, 3, 3, false));
    assert!(!queue_is_projected(&[1, 2, 5], 4, 3, 3, true));
    assert!(!queue_is_projected(&[0, 2, 4], 4, 3, 3, true));
    assert!(!queue_is_projected(&[2, 1, 4], 4, 3, 3, true));
    assert!(!queue_is_projected(&[1, 4, 4], 4, 3, 3, true));
}
