use super::*;

#[test]
fn response_binds_the_exact_payer_and_rollout_state() {
    let bind = |payer, kind, funding, reason, low| {
        bind_standing_response(
            StandingResponseIdentity {
                service: "service",
                issuer: "issuer",
                payer: "payer",
            },
            StandingResponseIdentity {
                service: "service",
                issuer: "issuer",
                payer,
            },
            1,
            kind,
            funding,
            reason,
            low,
        )
    };
    assert_eq!(
        bind("payer", "user", "normal", "not_billed", false),
        Some(CreditState::NotBilled)
    );
    assert_eq!(bind("payer", "user", "normal", "not_billed", true), None);
    assert_eq!(
        bind("payer", "user", "restricted", "used_up", true),
        Some(CreditState::Restricted)
    );
    assert_eq!(bind("other", "user", "restricted", "used_up", true), None);
    assert_eq!(
        bind("payer", "organization", "restricted", "used_up", true),
        None
    );
    assert_eq!(bind("payer", "user", "grace", "used_up", true), None);
}

#[test]
fn standing_keeps_latest_hint_and_unknown_never_pauses() {
    let zero = StandingEvidence {
        revision: 7,
        restricted_since_revision: Some(5),
        observed_at_ms: 1_000,
        valid_until_ms: 31_000,
        state: CreditState::Restricted,
        low: true,
    };
    let check = CreditStanding {
        highest_revision: 7,
        last: Some(zero),
    };
    let hinted = observe_hint(check, 8);
    assert_eq!(hinted.highest_revision, 8);
    assert_eq!(hinted.last, Some(zero));
    assert!(!refresh_pending(check));
    assert!(refresh_pending(hinted));
    assert_eq!(observe_answer(hinted, zero, 2_000), StandingUpdate::Stale);
    let yes = StandingEvidence {
        revision: 8,
        restricted_since_revision: None,
        state: CreditState::Normal,
        ..zero
    };
    let StandingUpdate::Stored(refreshed) = observe_answer(hinted, yes, 2_000) else {
        panic!("accept newer yes");
    };
    assert_eq!(
        may_start(true, StandingRead::Cached(check), 2_000, false),
        StartDecision::Refresh
    );
    assert_eq!(
        may_start(true, StandingRead::Unknown(check), 2_000, false),
        StartDecision::Refuse
    );
    assert_eq!(
        may_start(true, StandingRead::Refreshed(refreshed), 2_000, true),
        StartDecision::Allow
    );
    assert_eq!(
        may_start(true, StandingRead::Unknown(refreshed), 2_000, true),
        StartDecision::Unavailable
    );
    let outside = CreditStanding {
        highest_revision: 8,
        last: Some(StandingEvidence {
            state: CreditState::NotBilled,
            low: false,
            ..yes
        }),
    };
    assert_eq!(
        may_start(true, StandingRead::Cached(outside), 2_000, true),
        StartDecision::Refresh
    );
    assert_eq!(
        may_start(true, StandingRead::Unknown(outside), 2_000, true),
        StartDecision::Unavailable
    );
    assert_eq!(
        may_start(true, StandingRead::Refreshed(outside), 2_000, true),
        StartDecision::Allow
    );
    assert!(must_pause(true, StandingRead::Refreshed(check), 11_000));
    assert!(!must_pause(true, StandingRead::Refreshed(check), 11_001));
    assert!(!must_pause(true, StandingRead::Unknown(check), 2_000));
    assert!(!must_pause(true, StandingRead::Refreshed(hinted), 2_000));
    assert!(!low_checkpoint(hinted, 2_000));
    assert!(!refresh_pending(refreshed));
    assert!(low_checkpoint(refreshed, 30_999));
    assert!(!low_checkpoint(refreshed, 31_000));
}

#[test]
fn credit_episode_identity_and_cooldown() {
    let restricted = StandingEvidence {
        revision: 7,
        restricted_since_revision: Some(5),
        observed_at_ms: 86_400_500,
        valid_until_ms: 86_430_500,
        state: CreditState::Restricted,
        low: true,
    };
    let now = 86_401_000;
    let stored = observe_answer(CreditStanding::default(), restricted, now);
    let StandingUpdate::Stored(standing) = stored else {
        panic!("accept identity-bound restriction");
    };
    assert!(valid_restricted_episode(restricted));
    assert!(!valid_restricted_episode(StandingEvidence {
        restricted_since_revision: None,
        ..restricted
    }));
    assert!(!valid_restricted_episode(StandingEvidence {
        restricted_since_revision: Some(8),
        ..restricted
    }));
    assert_eq!(
        pause_episode(true, StandingRead::Refreshed(standing), now),
        Some(5)
    );
    assert_eq!(
        pause_episode(true, StandingRead::Cached(standing), now),
        None
    );
    assert_eq!(
        pause_episode(true, StandingRead::Unknown(standing), now),
        None
    );
    assert_eq!(exhaustion_notice(stored, None, Some(1_000), now), Some(5));
    assert_eq!(exhaustion_notice(stored, None, Some(1_001), now), None);
    assert_eq!(exhaustion_notice(stored, None, Some(now + 1), now), None);
    assert_eq!(exhaustion_notice(stored, Some(5), Some(1_000), now), None);
    assert_eq!(
        exhaustion_notice(stored, None, None, restricted.valid_until_ms),
        None
    );
    assert_eq!(
        exhaustion_notice(StandingUpdate::Stale, None, None, now),
        None
    );

    let refresh = StandingEvidence {
        revision: 9,
        ..restricted
    };
    let wrong_episode = StandingEvidence {
        restricted_since_revision: Some(6),
        ..refresh
    };
    assert!(episode_follows(restricted, refresh));
    assert!(!episode_follows(restricted, wrong_episode));
    assert_eq!(
        observe_answer(standing, wrong_episode, now),
        StandingUpdate::Conflicting
    );
    let recovered = StandingEvidence {
        revision: 8,
        state: CreditState::Normal,
        restricted_since_revision: None,
        ..restricted
    };
    let StandingUpdate::Stored(normal) = observe_answer(standing, recovered, now) else {
        panic!("accept the newer recovery");
    };
    assert_eq!(
        exhaustion_notice(StandingUpdate::Stored(normal), None, None, now),
        None
    );
    let restricted_again = StandingEvidence {
        restricted_since_revision: Some(9),
        ..refresh
    };
    assert!(episode_follows(recovered, restricted_again));
    let stale = observe_answer(normal, restricted, now);
    assert_eq!(stale, StandingUpdate::Stale);
    assert_eq!(
        exhaustion_notice(
            observe_answer(normal, restricted_again, now),
            Some(5),
            Some(1_000),
            now
        ),
        Some(9)
    );
}
