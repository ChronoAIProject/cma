use cma_core_store::agent_title_state::mutation::rules::{
    claim_identity, settlement, ClaimIdentity, ClaimMode, Effect, Mutation, Settlement, Source,
};

fn claim() -> ClaimIdentity<'static> {
    ClaimIdentity {
        holder: "worker",
        token: "token-a",
        mode: ClaimMode::Generate,
        acquired_ms: 1_000,
        expires_ms: 46_000,
    }
}

#[test]
fn claim_matches_every_retained_field() {
    let original = claim();
    assert!(claim_identity(&original, &original));
    for different in [
        ClaimIdentity {
            holder: "replacement",
            ..original
        },
        ClaimIdentity {
            token: "token-b",
            ..original
        },
        ClaimIdentity {
            mode: ClaimMode::FallbackOnly,
            ..original
        },
        ClaimIdentity {
            acquired_ms: 999,
            ..original
        },
        ClaimIdentity {
            expires_ms: 45_999,
            ..original
        },
    ] {
        assert!(!claim_identity(&original, &different));
    }
}

#[test]
fn title_settlement_requires_the_retained_result_and_claim() {
    let requested = claim();
    let generated = |proposed, lease, completion| Mutation::Automatic {
        effect: Effect::Accepted("retained title"),
        proposed,
        source: Source::Generated,
        requested,
        completion,
        lease,
    };
    assert_eq!(
        settlement(
            Some(Source::Fallback),
            generated("retained title", Some(requested), None)
        ),
        Settlement::Proceed
    );
    assert_eq!(
        settlement(None, generated("different title", Some(requested), None)),
        Settlement::Automatic(false)
    );
    assert_eq!(
        settlement(None, generated("retained title", None, None)),
        Settlement::Automatic(false)
    );
    assert_eq!(
        settlement(
            Some(Source::User),
            generated("retained title", Some(requested), None)
        ),
        Settlement::Automatic(false)
    );
    assert_eq!(
        settlement(
            Some(Source::Generated),
            generated("retained title", None, Some(requested))
        ),
        Settlement::Automatic(true)
    );

    let fallback = |requested| Mutation::Automatic {
        effect: Effect::Unresolved,
        proposed: "fallback title",
        source: Source::Fallback,
        requested,
        completion: None,
        lease: Some(requested),
    };
    assert_eq!(
        settlement(None, fallback(requested)),
        Settlement::Automatic(false)
    );
    assert_eq!(
        settlement(
            None,
            fallback(ClaimIdentity {
                mode: ClaimMode::FallbackOnly,
                ..requested
            })
        ),
        Settlement::Proceed
    );
    assert_eq!(settlement(None, Mutation::User), Settlement::Proceed);
    assert_eq!(
        settlement(Some(Source::Fallback), Mutation::User),
        Settlement::AlreadySet
    );
}
