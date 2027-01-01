use cma_conversation_service::observation_cache_admission_rules::*;

#[test]
fn observation_readiness_preserves_the_reached_second_read() {
    use ObservationReadiness::{Available, InspectSecond, Refused};
    assert_eq!(observation_readiness(false, None), Refused);
    assert_eq!(observation_readiness(true, None), InspectSecond);
    assert_eq!(observation_readiness(true, Some(true)), Available);
    assert_eq!(observation_readiness(true, Some(false)), Refused);
    assert_eq!(observation_readiness(false, Some(true)), Refused);
}

#[test]
fn observation_page_cache_applies_both_limits_and_the_lease_and_store() {
    use SourcePageAdmission::{Insert, InspectLease, InspectStore, Skip};
    let limit = 4 * 1024 * 1024;
    assert_eq!(observation_page_admission(limit, limit, 201, None, None), InspectLease);
    assert_eq!(observation_page_admission(limit, limit, 201, Some(true), None), InspectStore);
    assert_eq!(observation_page_admission(limit, limit, 201, Some(true), Some(true)), Insert);
    assert_eq!(observation_page_admission(8, limit, 1, Some(false), Some(true)), Skip);
    assert_eq!(observation_page_admission(8, limit, 1, Some(true), Some(false)), Skip);
    assert_eq!(observation_page_admission(8, limit, 202, Some(true), Some(true)), Skip);
    assert_eq!(observation_page_admission(limit + 1, limit, 1, Some(true), Some(true)), Skip);
}

#[test]
fn observation_window_cache_checks_weight_before_custody() {
    use ObservationOutputAdmission::{Insert, InspectLease, InspectStore, Skip};
    assert_eq!(observation_window_admission(4194305, 4194304, None, None), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, None, None), InspectLease);
    assert_eq!(observation_window_admission(8, 4194304, Some(false), Some(true)), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, Some(true), None), InspectStore);
    assert_eq!(observation_window_admission(8, 4194304, Some(true), Some(false)), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, Some(true), Some(true)), Insert);
}

#[test]
fn observation_memo_cache_checks_custody_before_encoding() {
    use ObservationOutputAdmission::{Encode, Insert, InspectStore, Skip};
    assert_eq!(observation_memo_admission(false, None, None, 4194304), Skip);
    assert_eq!(observation_memo_admission(true, None, None, 4194304), InspectStore);
    assert_eq!(observation_memo_admission(true, Some(false), None, 4194304), Skip);
    assert_eq!(observation_memo_admission(true, Some(true), None, 4194304), Encode);
    assert_eq!(observation_memo_admission(true, Some(true), Some(4194305), 4194304), Skip);
    assert_eq!(observation_memo_admission(true, Some(true), Some(4194304), 4194304), Insert);
}

#[test]
fn observation_page_reads_the_original_key_and_preserves_the_hit() {
    let key = vec![4, 9];
    let ObservationPageRead::Lookup(bytes) = observation_page_read::<String>(Some(&key), None)
    else {
        panic!("a complete key must reach the cache");
    };
    assert_eq!(bytes, &[4, 9]);
    assert_eq!(bytes.as_ptr(), key.as_ptr());

    let cached = std::sync::Arc::new(vec![83]);
    let ObservationPageRead::Cached(page) =
        observation_page_read(Some(&key), Some(Some(cached.clone())))
    else {
        panic!("the exact cached page must be returned");
    };
    assert!(std::sync::Arc::ptr_eq(&page, &cached));
    assert!(matches!(
        observation_page_read::<String>(Some(&key), Some(None)),
        ObservationPageRead::Load
    ));
    assert!(matches!(
        observation_page_read(None, Some(Some(cached))),
        ObservationPageRead::Load
    ));
}


#[test]
fn observation_page_counts_every_entry_and_returns_the_first_error() {
    let size = |entry: &usize| if *entry > 10 { Err(*entry) } else { Ok(*entry) };
    let no_overflow = |_, _| panic!("a small page overflowed");
    assert_eq!(source_page_weight(&[4, 9, 2], size, no_overflow), Ok(15));
    assert_eq!(source_page_weight(&[4, 11, 15], |entry| {
        assert_ne!(*entry, 15, "an entry after the first error was read");
        size(entry)
    }, no_overflow), Err(11));
    let wrapped = source_page_weight(&[usize::MAX, 2], |entry| Ok::<_, ()>(*entry), |total, size| {
        assert_eq!((total, size), (usize::MAX, 2));
    });
    assert_eq!(wrapped, Ok(1));
}

#[test]
fn observation_fold_key_preserves_tag_name_and_the_complete_fingerprint() {
    let mut fingerprint = [9u8; 32];
    fingerprint[31] = 18;
    let key = observation_fold_memo_key(b"ca", &fingerprint);
    assert_eq!(key.len(), 35);
    assert_eq!(&key[..4], &[3, 99, 97, 9]);
    assert_eq!(&key[3..], &fingerprint);
    assert_ne!(key, observation_fold_memo_key(b"cb", &fingerprint));
}

#[test]
fn observation_fold_memo_records_only_the_original_returned_value_and_weight() {
    use ObservationFoldMemo::{Keep, Record};
    assert!(matches!(observation_fold_memo_update::<u64>(None), Keep));
    assert!(matches!(observation_fold_memo_update(Some((71u64, 29))), Record(71, 29)));
}
