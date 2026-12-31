use cma_conversation_domain::title_effect_claim::{title_effect_matches_claim, TitleClaimIdentity};
use cma_conversation_domain::title_effect_intent::{
    valid_title_effect_agent, valid_title_effect_fields, valid_title_holder, TitleEffectFields,
};

#[test]
fn title_effect_requires_the_original_generation_claim() {
    let intent = TitleClaimIdentity {
        agent: "agent",
        holder: "holder",
        token: "token",
        acquired_ms: 10,
        expires_ms: 45_010,
    };
    let claim = TitleClaimIdentity {
        agent: "agent",
        holder: "holder",
        token: "token",
        acquired_ms: Some(10),
        expires_ms: Some(45_010),
    };
    assert!(title_effect_matches_claim(intent, claim, true));
    assert!(!title_effect_matches_claim(intent, claim, false));
    for other in [
        TitleClaimIdentity {
            agent: "other",
            ..claim
        },
        TitleClaimIdentity {
            holder: "other",
            ..claim
        },
        TitleClaimIdentity {
            token: "other",
            ..claim
        },
        TitleClaimIdentity {
            acquired_ms: None,
            ..claim
        },
        TitleClaimIdentity {
            acquired_ms: Some(11),
            ..claim
        },
        TitleClaimIdentity {
            expires_ms: None,
            ..claim
        },
        TitleClaimIdentity {
            expires_ms: Some(45_011),
            ..claim
        },
    ] {
        assert!(!title_effect_matches_claim(intent, other, true));
    }
}

#[test]
fn title_effect_intent_requires_both_digests_and_exact_claim_window() {
    let exact = TitleEffectFields {
        holder: "\u{a0}owner",
        claim_token: "token",
        strategy: "strategy",
        turn_sequence: i64::MAX as u64,
        acquired_ms: 7,
        expires_ms: 45_007,
        digests_valid: true,
    };
    assert!(valid_title_effect_fields(exact, 45_000));
    assert!(valid_title_effect_agent(&"é".repeat(128)));
    assert!(!valid_title_effect_agent(&"é".repeat(129)));
    assert!(!valid_title_effect_agent(""));
    assert!(valid_title_holder(&"é".repeat(128)));
    assert!(!valid_title_holder(&"é".repeat(129)));
    assert!(!valid_title_holder("\u{2003} \t"));
    assert!(!valid_title_holder(""));
    for fields in [
        TitleEffectFields {
            holder: "\u{a0}\t",
            ..exact
        },
        TitleEffectFields {
            claim_token: "",
            ..exact
        },
        TitleEffectFields {
            strategy: "",
            ..exact
        },
        TitleEffectFields {
            turn_sequence: 0,
            ..exact
        },
        TitleEffectFields {
            turn_sequence: i64::MAX as u64 + 1,
            ..exact
        },
        TitleEffectFields {
            expires_ms: 45_006,
            ..exact
        },
        TitleEffectFields {
            expires_ms: 45_008,
            ..exact
        },
        TitleEffectFields {
            digests_valid: false,
            ..exact
        },
    ] {
        assert!(!valid_title_effect_fields(fields, 45_000));
    }
}

#[test]
fn title_retry_preserves_original_delay_at_every_edge() {
    use cma_conversation_domain::title_effect_claim::title_retry_multiplier;

    for (attempts, multiplier) in [(0, 1), (1, 1), (2, 2), (3, 4), (4, 4), (u32::MAX, 4)] {
        assert_eq!(title_retry_multiplier(attempts), multiplier);
    }
}
