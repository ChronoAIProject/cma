use super::*;

#[tokio::test(start_paused = true)]
async fn refusal_windows_are_bounded_and_have_distinct_owners() {
    use FetchAnswer::*;
    let owner = SubjectId::new("owner");
    let other = SubjectId::new("other");
    let cache = Cache::default();
    for answer in [ProofRefused, PersonNeeded, Unclear, AccountClosed, Fetched] {
        cache.remember(&owner, answer, None);
        assert_eq!(cache.get(&owner), None);
    }
    let link = "https://issuer.example.test/oauth-consent";
    for (answer, seconds) in [(ConsentNeeded, 5), (NotKnown, 30), (NotOffered, 300)] {
        cache.remember(&owner, answer, Some(link));
        tokio::time::advance(std::time::Duration::from_secs(seconds - 1)).await;
        let expected = if answer == ConsentNeeded {
            assert_eq!(cache.get(&other), None);
            Some(link.to_owned())
        } else {
            assert_eq!(cache.get(&other), Some((answer, None)));
            None
        };
        assert_eq!(cache.get(&owner), Some((answer, expected)));
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        assert_eq!(cache.get(&owner), None);
    }
    cache.remember(&owner, ConsentNeeded, Some(link));
    tokio::time::advance(std::time::Duration::from_millis(1)).await;
    for i in 0..MAX_PEOPLE {
        cache.remember(
            &SubjectId::new(format!("member-{i}")),
            ConsentNeeded,
            Some(link),
        );
    }
    assert_eq!(cache.get(&owner), None);
    assert_eq!(cache.0.lock().unwrap().consent.len(), MAX_PEOPLE);
}
