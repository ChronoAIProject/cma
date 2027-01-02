use super::*;

#[tokio::test(start_paused = true)]
async fn only_provider_wide_refusals_have_a_waiting_period() {
    use FetchAnswer::*;
    let cache = Cache::default();
    for answer in [
        ConsentNeeded,
        ProofRefused,
        PersonNeeded,
        Unclear,
        AccountClosed,
        Fetched,
    ] {
        cache.remember(answer);
        assert_eq!(cache.get(), None);
    }
    for (answer, seconds) in [(NotKnown, 30), (NotOffered, 300)] {
        cache.remember(answer);
        tokio::time::advance(std::time::Duration::from_secs(seconds - 1)).await;
        assert_eq!(cache.get(), Some(answer));
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        assert_eq!(cache.get(), None);
    }
}
