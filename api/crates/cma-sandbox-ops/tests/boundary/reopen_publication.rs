use cma_sandbox_ops::worker::lifecycle::reopen_publication::*;

#[test]
fn reopen_generation_rule() {
    assert_eq!(reopen_generation(Some(7), true, false, false, 2), Some(8));
    assert_eq!(reopen_generation(Some(7), true, false, false, 9), Some(9));
    assert_eq!(reopen_generation(Some(7), true, false, true, 9), None);
    assert_eq!(reopen_generation(Some(7), true, true, false, 9), None);
    assert_eq!(reopen_generation(Some(7), false, false, false, 9), None);
    assert_eq!(reopen_generation(Some(0), true, false, false, 9), None);
    assert_eq!(reopen_generation(None, true, false, false, 9), None);
    assert_eq!(
        reopen_generation(Some(u64::MAX), true, false, false, 9),
        None
    );
}

#[test]
fn reopen_sequence_rule() {
    assert_eq!(reopen_sequence(0, 2), Some(2));
    assert_eq!(reopen_sequence(9, 2), Some(11));
    assert_eq!(reopen_sequence(u64::MAX - 2, 2), Some(u64::MAX));
    assert_eq!(reopen_sequence(u64::MAX - 1, 2), None);
}
