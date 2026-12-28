use std::cell::RefCell;

use super::checks::accepts_candidate;

#[test]
fn candidate_checks_only_the_required_prefix_in_order() {
    type Case = (u64, u16, bool, bool, &'static [&'static str]);
    let rows: &[Case] = &[
        (41, 382, true, false, &[]),
        (42, 381, true, false, &["parent shard"]),
        (
            42,
            382,
            false,
            false,
            &["parent shard", "bucket assignment"],
        ),
        (42, 382, true, true, &["parent shard", "bucket assignment"]),
    ];
    for &(revision, parent, assigned, expected, expected_calls) in rows {
        let calls = RefCell::new(Vec::new());
        let accepted = accepts_candidate(
            42,
            revision,
            382,
            || {
                calls.borrow_mut().push("parent shard");
                parent
            },
            |shard| {
                assert_eq!(shard, 382);
                calls.borrow_mut().push("bucket assignment");
                assigned
            },
        );
        assert_eq!(accepted, expected);
        assert_eq!(calls.into_inner().as_slice(), expected_calls);
    }
}
