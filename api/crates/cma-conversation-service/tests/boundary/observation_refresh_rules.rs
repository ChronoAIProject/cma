use cma_conversation_service::observation_refresh_rules::{observation_refresh, ObservationRefresh};
use std::cmp::Ordering;

#[test]
fn refresh_uses_the_exact_token_and_strict_window() {
    let original = ("agent", "created", "host", 7);
    for stale in [
        ("other", "created", "host", 7),
        ("agent", "different", "host", 7),
        ("agent", "created", "other", 7),
        ("agent", "created", "host", 8),
    ] {
        assert_eq!(
            observation_refresh(original, stale, Ordering::Less, Some(true)),
            ObservationRefresh::Revoke,
        );
    }
    for expired in [Ordering::Equal, Ordering::Greater] {
        assert_eq!(
            observation_refresh(original, original, expired, None),
            ObservationRefresh::Revoke,
        );
    }
    assert_eq!(observation_refresh(original, original, Ordering::Less, None), ObservationRefresh::Renew);
    assert_eq!(observation_refresh(original, original, Ordering::Less, Some(false)), ObservationRefresh::Revoke);
    assert_eq!(observation_refresh(original, original, Ordering::Less, Some(true)), ObservationRefresh::InspectSnapshot);
}
