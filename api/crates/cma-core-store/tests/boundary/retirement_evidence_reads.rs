use cma_core_store::retirement_evidence_reads::{
    first_matching_evidence, retirement_child_fence_number, retirement_cleanup_start,
    retirement_pool_claim_adoption,
};

#[test]
fn only_the_first_reached_evidence_or_error_wins() {
    let qualifies = |row: &i32| match *row {
        0 => Ok(false),
        1 => Ok(true),
        error => Err(error),
    };
    assert_eq!(
        first_matching_evidence(&[0, 1, 1, -1], qualifies),
        Ok(Some(1))
    );
    assert_eq!(first_matching_evidence(&[0, -1, 1], qualifies), Err(-1));
    assert_eq!(first_matching_evidence(&[0], qualifies), Ok(None));
}

#[test]
fn a_start_error_survives_the_final_attempt() {
    let read = retirement_cleanup_start::<u64, &str>;
    assert_eq!(read(Ok(2), false), Ok(Some(2)));
    assert_eq!(read(Err((true, "retry")), true), Ok(None));
    assert_eq!(read(Err((true, "last")), false), Err("last"));
    assert_eq!(read(Err((false, "failed")), true), Err("failed"));
}

#[test]
fn missing_zero_and_negative_fences_are_distinct() {
    let read = |number| retirement_child_fence_number(number, "negative");
    assert_eq!(read(None), Ok(None));
    assert_eq!(read(Some(0)), Ok(Some(0)));
    assert_eq!(read(Some(-1)), Err("negative"));
    assert_eq!(read(Some(i64::MAX)), Ok(Some(i64::MAX as u64)));
}

#[test]
fn adoption_requires_its_exact_evidence() {
    assert!(retirement_pool_claim_adoption(Some("adopted"), "adopted"));
    assert!(!retirement_pool_claim_adoption(Some("settled"), "adopted"));
    assert!(!retirement_pool_claim_adoption(None, "adopted"));
}
