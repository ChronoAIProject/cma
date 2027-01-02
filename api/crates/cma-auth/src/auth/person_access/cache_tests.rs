use super::*;

#[tokio::test(start_paused = true)]
async fn only_definite_answers_start_a_new_two_round_lifetime() {
    let cache = Cache::default();
    let offered = || {
        let (state, age) = cache.read();
        may_ask(state, age)
    };
    assert!(!offered() && !cache.off());
    for answer in [
        FetchAnswer::Fetched,
        FetchAnswer::NotOffered,
        FetchAnswer::NotKnown,
    ] {
        cache.observe(answer);
        tokio::time::advance(Duration::from_secs(300)).await;
        for ambiguous in [
            FetchAnswer::ConsentNeeded,
            FetchAnswer::ProofRefused,
            FetchAnswer::PersonNeeded,
            FetchAnswer::Unclear,
            FetchAnswer::AccountClosed,
        ] {
            cache.observe(ambiguous);
        }
        tokio::time::advance(Duration::from_secs(300)).await;
        assert_eq!(offered(), answer == FetchAnswer::Fetched);
        assert_eq!(cache.off(), answer != FetchAnswer::Fetched);
        tokio::time::advance(Duration::from_nanos(1)).await;
        assert!(!offered() && !cache.off());
    }
}

#[test]
fn a_poisoned_cache_cannot_replace_or_reveal_an_observation() {
    let cache = Cache::default();
    cache.observe(FetchAnswer::Fetched);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _entry = cache.last.lock().unwrap();
        panic!("interrupted cache write");
    }));
    assert_eq!(cache.read(), (OfferState::Unknown, 0));
    cache.observe(FetchAnswer::NotOffered);
    assert_eq!(cache.read(), (OfferState::Unknown, 0));
    let saved = cache.last.lock().unwrap_err().into_inner();
    assert_eq!(saved.unwrap().0, OfferState::Offered);
}
