//! Both values reach the comparison of their own type, and its answer is the one that counts.
use cma_core_store::compared::rules::{same_values, Compared};

#[test]
fn a_comparison_reads_both_values() {
    for (actual, expected, same) in [(7, 7, true), (7, 8, false), (8, 7, false)] {
        let values = Compared {
            actual: &actual,
            expected: &expected,
            equal: <u8 as PartialEq>::eq,
        };
        assert_eq!(same_values(values), same);
    }

    // A comparison may read two types, and the first value stays the one that was read.
    let holds = |text: &str, length: usize| {
        same_values(Compared {
            actual: &text,
            expected: &length,
            equal: |text: &&str, length: &usize| text.len() == *length,
        })
    };
    assert!(holds("three", 5));
    assert!(!holds("three", 3));
}
