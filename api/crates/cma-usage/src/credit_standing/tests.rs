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
        exhausted_credit: true,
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
        exhausted_credit: false,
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
        StartDecision::Allow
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
        StartDecision::Allow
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
    assert_eq!(notice_clock_write(5, 1, false), Some(5));
    assert_eq!(notice_clock_write(5, 0, true), Some(5));
    assert_eq!(notice_clock_write(5, 0, false), None);
    assert_eq!(notice_clock_write(5, 2, false), None);
    let restricted = StandingEvidence {
        revision: 7,
        restricted_since_revision: Some(5),
        exhausted_credit: true,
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
    let held = StandingEvidence {
        exhausted_credit: exhausted_credit_reason(CreditState::Restricted, "wallet_on_hold"),
        ..restricted
    };
    let active = observe_answer(CreditStanding::default(), held, now);
    let StandingUpdate::Stored(active_read) = active else {
        panic!("accept a wallet hold");
    };
    assert_eq!(
        pause_episode(true, StandingRead::Refreshed(active_read), now),
        Some(5)
    );
    assert_eq!(exhaustion_notice(active, None, None, now), None);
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
        exhausted_credit: false,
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

#[test]
fn zero_standing_cannot_supersede_prior_provider_evidence() {
    let outside = StandingEvidence {
        revision: 0,
        restricted_since_revision: None,
        exhausted_credit: false,
        observed_at_ms: 100,
        valid_until_ms: 310,
        state: CreditState::NotBilled,
        low: false,
    };
    let empty = CreditStanding::default();
    let StandingUpdate::Stored(stored) = observe_answer(empty, outside, 200) else {
        panic!("accept the provider's unbilled baseline");
    };
    assert_eq!(stored.highest_revision, 0);
    assert_eq!(stored.last, Some(outside));
    assert_eq!(
        may_start(true, StandingRead::Refreshed(stored), 200, true),
        StartDecision::Allow
    );
    assert_eq!(
        may_start(true, StandingRead::Unknown(empty), 200, true),
        StartDecision::Allow
    );
    assert_eq!(pause_episode(true, StandingRead::Unknown(empty), 200), None);
    for incoming in [
        StandingEvidence {
            low: true,
            ..outside
        },
        StandingEvidence {
            state: CreditState::Normal,
            ..outside
        },
        StandingEvidence {
            restricted_since_revision: Some(1),
            ..outside
        },
        StandingEvidence {
            exhausted_credit: true,
            ..outside
        },
        StandingEvidence {
            valid_until_ms: 200,
            ..outside
        },
    ] {
        assert_eq!(
            observe_answer(empty, incoming, 200),
            StandingUpdate::Invalid
        );
    }
    let hinted = observe_hint(stored, 1);
    assert_eq!(
        observe_answer(hinted, outside, 200),
        StandingUpdate::Invalid
    );
    let inconsistent_legacy = CreditStanding {
        highest_revision: 0,
        last: Some(StandingEvidence {
            revision: 1,
            ..outside
        }),
    };
    assert_eq!(
        observe_answer(inconsistent_legacy, outside, 200),
        StandingUpdate::Invalid
    );
}
