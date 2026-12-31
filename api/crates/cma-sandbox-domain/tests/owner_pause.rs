use cma_sandbox_domain::owner_pause::{credit_pause_cause, OwnerPauseCause};

#[test]
fn credit_pause_cause_keeps_the_exact_episode() {
    for (person, service, standing, episode, expected) in [
        ("a", "b", 1, None, None),
        ("a", "b", 1, Some(0), None),
        ("a", "b", 1, Some(2), None),
        ("a", "b", 1, Some(1), Some(("a", "b", 1))),
        ("a", "b", 3, Some(1), Some(("a", "b", 1))),
        ("a", "b", 3, Some(3), Some(("a", "b", 3))),
        ("a", "c", 3, Some(1), Some(("a", "c", 1))),
        ("c", "b", 3, Some(1), Some(("c", "b", 1))),
        (
            "a",
            "b",
            u64::MAX,
            Some(u64::MAX),
            Some(("a", "b", u64::MAX)),
        ),
    ] {
        let cause = credit_pause_cause(person, service, standing, episode);
        let key = cause
            .as_ref()
            .map(|OwnerPauseCause::CreditStop(episode)| episode.key());
        assert_eq!(key, expected);
    }
}
