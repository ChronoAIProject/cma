use cma_conversation_domain::feedback_page::{
    feedback_page_more, valid_feedback_page_limit, valid_feedback_page_row,
};

#[test]
fn a_feedback_page_is_bounded_and_ordered() {
    let limits = [0, 1, 200, 201, u16::MAX].map(valid_feedback_page_limit);
    assert_eq!(limits, [false, true, true, false, false]);
    let more = [0, 2, 3, 4, usize::MAX].map(|returned| feedback_page_more(returned, 2));
    assert_eq!(more, [Some(false), Some(false), Some(true), None, None]);
    assert!(valid_feedback_page_row(4, 5, 9));
    assert!(valid_feedback_page_row(4, 9, 9));
    assert!(!valid_feedback_page_row(4, 10, 9));
    assert!(!valid_feedback_page_row(9, 9, 9));
}
