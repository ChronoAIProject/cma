use cma_core_store::agent_worker_transaction::contention::{
    backoff,
    rules::{
        publication_refusal, publication_reported, retry_waits, write_conflict, PublicationFailure,
        RefusalSource,
    },
};

#[test]
fn a_conflict_names_its_own_check() {
    let lease = |lease_held| RefusalSource::Validation { lease_held };
    assert_eq!(
        publication_refusal(true, RefusalSource::OwnerAuthority),
        Some(PublicationFailure::OwnerAuthorityRefused)
    );
    assert_eq!(
        publication_refusal(true, lease(false)),
        Some(PublicationFailure::WorkLeaseChanged)
    );
    assert_eq!(publication_refusal(true, lease(true)), None);
    for source in [RefusalSource::OwnerAuthority, lease(false), lease(true)] {
        assert_eq!(publication_refusal(false, source), None);
    }
}

#[test]
fn only_repeated_or_slow_publications_wait_and_report() {
    assert!(write_conflict(Some(112)));
    assert!(!write_conflict(Some(11_000)) && !write_conflict(None));
    assert!(!retry_waits(0) && retry_waits(1) && retry_waits(usize::MAX));
    assert!(!publication_reported(99, 1) && !publication_reported(0, 0));
    assert!(publication_reported(100, 1) && publication_reported(0, 2));
}

#[tokio::test(start_paused = true)]
async fn each_retry_waits_its_base_delay_and_at_most_fifteen_milliseconds_more() {
    let started = tokio::time::Instant::now();
    backoff(0, 7).await;
    assert_eq!(started.elapsed(), std::time::Duration::ZERO);
    // The base delay is 10, 20, 40 and then 80 ms. The timer may round up by 1 ms.
    for (attempt, base) in [(1, 10), (2, 20), (3, 40), (4, 80), (9, 80)] {
        for jitter in 0..32 {
            let started = tokio::time::Instant::now();
            backoff(attempt, jitter).await;
            let waited = started.elapsed().as_millis();
            assert!(
                (base..=base + 16).contains(&waited),
                "{attempt} {jitter} {waited}"
            );
        }
    }
}
