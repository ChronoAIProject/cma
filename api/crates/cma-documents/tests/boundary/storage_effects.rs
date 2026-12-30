use cma_documents::rules::*;
use std::cmp::Ordering;

#[test]
fn storage_attempt_and_status_boundaries() {
    assert_eq!(storage_transport(false), StorageTransport::Legacy);
    assert_eq!(storage_transport(true), StorageTransport::Resilient);
    assert_eq!(storage_deadline(Ordering::Less), Ok(()));
    assert_eq!(
        storage_deadline(Ordering::Equal),
        Err(DocumentError::Unavailable)
    );
    assert_eq!(
        storage_deadline(Ordering::Greater),
        Err(DocumentError::Unavailable)
    );
    for status in [200, 204, 299] {
        assert!(storage_http_success(status));
    }
    for status in [199, 300, 401] {
        assert!(!storage_http_success(status));
    }
    for transport in [StorageTransport::Legacy, StorageTransport::Resilient] {
        for status in [199, 200, 299, 300, 401, 502, 503, 504, 505] {
            for state in [CredentialReplay::Available, CredentialReplay::Used] {
                let expected = match (state, status) {
                    (CredentialReplay::Available, 401) => {
                        StorageHttpOutcome::Refresh(CredentialReplay::Used)
                    }
                    (_, 200..=299) => StorageHttpOutcome::Accept,
                    _ => StorageHttpOutcome::Refuse {
                        error: DocumentError::Unavailable,
                        retryable: transport == StorageTransport::Resilient
                            && (502..=504).contains(&status),
                    },
                };
                assert_eq!(storage_http_outcome(transport, state, status), expected);
            }
        }
    }
    assert_eq!(
        legacy_attempts(),
        [CredentialReplay::Available, CredentialReplay::Used]
    );
}

#[test]
fn fallback_listing_and_fenced_delete_boundaries() {
    assert!(fenced_delete_status(200));
    assert!(!fenced_delete_status(204));
    assert!(!fenced_delete_status(404));
    assert_eq!(bucket_reply(false), Ok(()));
    assert_eq!(bucket_reply(true), Err(DocumentError::Corrupt));
    let rows = (0..257).map(|i| format!("{i:03}")).collect::<Vec<_>>();
    assert_eq!(
        bucket_page(rows[..256].to_vec()),
        Ok((rows[..256].to_vec(), None))
    );
    assert_eq!(
        bucket_page(rows.clone()),
        Ok((rows[..256].to_vec(), Some("255".into())))
    );
    let mut extended = rows;
    extended[255] = "界".repeat(1365) + "x";
    assert_eq!(
        bucket_page(extended.clone()).unwrap().1,
        Some(extended[255].clone())
    );
    extended[255].push('x');
    assert_eq!(bucket_page(extended.clone()), Err(DocumentError::Corrupt));
    assert_eq!(
        bucket_page(extended[..256].to_vec()),
        Ok((extended[..256].to_vec(), None))
    );
}

#[test]
fn storage_retry_and_cache_clock_boundaries() {
    assert_eq!(retry_field(429, Some(b"99")), RetryField::Seconds);
    assert_eq!(retry_field(429, Some(b"")), RetryField::Date);
    assert_eq!(retry_field(429, Some(b"Tue")), RetryField::Date);
    assert_eq!(retry_field(503, Some(b"99")), RetryField::Ignore);
    assert_eq!(retry_field(429, None), RetryField::Ignore);
    assert_eq!(retry_date_nanos(Ok(73)), 73);
    assert_eq!(retry_date_nanos(Err(())), 0);
    assert_eq!(
        storage_cache_decision(None, 0, false, Ordering::Equal),
        Ok((false, true))
    );
    assert_eq!(
        storage_cache_decision(None, 0, false, Ordering::Less),
        Err(DocumentError::Unavailable)
    );
    assert_eq!(
        storage_cache_decision(Some(719_999_999_999), 3600, false, Ordering::Greater),
        Ok((true, true))
    );
    assert_eq!(
        storage_cache_decision(Some(720_000_000_000), 3600, false, Ordering::Greater),
        Ok((true, false))
    );
    assert_eq!(jitter_millis(30_000), 30_000);
    assert_eq!(jitter_millis(u64::MAX as u128 + 1), u64::MAX);
}
