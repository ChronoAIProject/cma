use cma_sandbox_ops::worker::turn_timeout_rules::{
    turn_timeout_candidate, turn_timeout_overdue_ms, turn_timeout_page_complete,
};

#[test]
fn turn_timeout_candidate_rule() {
    let policy = String::from("original command");
    assert!(turn_timeout_candidate(None::<(&String, bool, i64)>, 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, false, 21)), 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, true, 20)), 21).is_none());
    let selected = turn_timeout_candidate(Some((&policy, true, 21)), 21).unwrap();
    assert!(std::ptr::eq(selected, &policy));
}

#[test]
fn turn_timeout_page_complete_rule() {
    assert!(turn_timeout_page_complete(0, 32));
    assert!(turn_timeout_page_complete(31, 32));
    assert!(!turn_timeout_page_complete(32, 32));
    assert!(!turn_timeout_page_complete(33, 32));
}

#[test]
fn turn_timeout_overdue_ms_rule() {
    assert_eq!(turn_timeout_overdue_ms(15, 15), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MIN, i64::MAX), 0);
    assert_eq!(turn_timeout_overdue_ms(i64::MAX, i64::MIN), i64::MAX);
    assert_eq!(turn_timeout_overdue_ms(15, -3), 18);
}
