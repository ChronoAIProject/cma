use cma_sandbox_ops::worker::turn_timeout_rules::turn_timeout_candidate;

#[test]
fn turn_timeout_candidate_rule() {
    let policy = String::from("original command");
    assert!(turn_timeout_candidate(None::<(&String, bool, i64)>, 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, false, 21)), 21).is_none());
    assert!(turn_timeout_candidate(Some((&policy, true, 20)), 21).is_none());
    let selected = turn_timeout_candidate(Some((&policy, true, 21)), 21).unwrap();
    assert!(std::ptr::eq(selected, &policy));
}
