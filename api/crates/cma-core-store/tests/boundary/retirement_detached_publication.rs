use cma_core_store::retirement_detached_publication::*;

#[test]
fn only_an_adopted_claim_can_recover_a_stored_home() {
    assert_eq!(detached_claim::<u8>(None, false), Ok(None));
    assert_eq!(detached_claim::<u8>(None, true), Err(()));
    assert_eq!(detached_claim(Some(11), false), Ok(Some(11)));
    assert_eq!(detached_claim(Some(11), true), Ok(Some(11)));
    assert!(detached_allocation::<u8>(Ok("original"), "original"));
    assert!(!detached_allocation::<u8>(Ok("foreign"), "original"));
    assert!(!detached_allocation(Err(7u8), "original"));
}

#[test]
fn only_the_matching_receipt_counts_and_validation_precedes_duplicates() {
    let candidate = |receipt| detached_published_candidate(4, receipt, "original");
    assert_eq!(candidate(Some((9, Some("original")))), Some((4, 9)));
    assert_eq!(candidate(Some((9, Some("foreign")))), None);
    assert_eq!(candidate(Some((9, None))), None);
    assert_eq!(candidate(None), None);
    assert_eq!(detached_published_fold(None, 4, Ok(()), 8), Ok(4));
    assert_eq!(detached_published_fold(Some(4), 9, Err(7), 8), Err(7));
    assert_eq!(detached_published_fold(Some(4), 9, Ok(()), 8), Err(8));
}

#[test]
fn published_replay_and_receiptless_primary_are_distinct() {
    assert_eq!(
        detached_publication_route(Some(4), Some(8)),
        DetachedPublication::VerifyPublished(4)
    );
    assert_eq!(
        detached_publication_route(None::<u8>, Some(8)),
        DetachedPublication::CheckPrimary(8)
    );
    assert_eq!(
        detached_publication_route::<u8, u8>(None, None),
        DetachedPublication::Publish
    );
    assert!(detached_published_replay(true, Some(23), |value| value == 23));
    assert!(!detached_published_replay(true, Some(19), |value| value == 23));
    assert!(!detached_published_replay(false, Some(23), |_| panic!()));
    assert!(!detached_published_replay::<u8>(true, None, |_| panic!()));
    assert!(detached_primary_compatible::<u8>(true, None));
    assert!(!detached_primary_compatible::<u8>(false, None));
    assert!(!detached_primary_compatible(true, Some(7)));
}
