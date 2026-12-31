use cma_core_store::agent_title_state::mutation::rules::{
    claim_identity, settlement, stored_title_authorized, title_attempted_lease,
    title_empty_metadata, title_projection_matches, title_user_token, ClaimIdentity, ClaimMode,
    Effect, Mutation, Settlement, Source, TitleProjection,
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

#[test]
fn title_timestamp_validates_the_selected_recorded_or_creation_value() {
    use cma_core_store::agent_title_state::mutation::rules::title_set_at;
    use layer2_core::seconds_from_rfc3339;

    let creation = "1970-01-01T00:00:00Z";
    let recorded = "1970-01-01T00:00:01Z";
    assert_eq!(title_set_at(Some(recorded), creation), recorded);
    assert_eq!(
        seconds_from_rfc3339(title_set_at(Some(recorded), creation)),
        Some(1)
    );
    assert_eq!(seconds_from_rfc3339(title_set_at(None, creation)), Some(0));
    assert_eq!(
        seconds_from_rfc3339(title_set_at(Some("invalid"), creation)),
        None
    );
}

#[test]
fn stored_source_defaults_only_for_missing_metadata() {
    use cma_core_store::agent_title_state::mutation::rules::title_stored_source;

    assert_eq!(title_stored_source(None), Ok(Source::User));
    assert_eq!(title_stored_source(Some("user")), Ok(Source::User));
    assert_eq!(
        title_stored_source(Some("generated")),
        Ok(Source::Generated)
    );
    assert_eq!(title_stored_source(Some("fallback")), Ok(Source::Fallback));
    for unknown in ["", "Fallback", "user ", "automatic"] {
        assert_eq!(title_stored_source(Some(unknown)), Err(()));
    }
}

#[test]
fn legacy_missing_projection_and_explicit_null_have_distinct_meaning() {
    assert!(title_projection_matches(
        Some("Original"),
        TitleProjection::Missing
    ));
    assert!(title_projection_matches(None, TitleProjection::Missing));
    assert!(!title_projection_matches(
        Some("Original"),
        TitleProjection::Null
    ));
    assert!(title_projection_matches(None, TitleProjection::Null));
    assert!(title_projection_matches(
        Some("Original"),
        TitleProjection::Text("Original")
    ));
    assert!(!title_projection_matches(
        Some("Original"),
        TitleProjection::Text("Different")
    ));
    assert!(!title_projection_matches(
        None,
        TitleProjection::Text("Original")
    ));
}

#[test]
fn only_exact_completed_authority_supports_a_stored_title() {
    assert!(stored_title_authorized(Source::User, false, false, None));
    assert!(!stored_title_authorized(
        Source::User,
        true,
        false,
        Some(ClaimMode::Generate)
    ));
    assert!(!stored_title_authorized(Source::User, false, true, None));
    assert!(stored_title_authorized(
        Source::Fallback,
        true,
        false,
        Some(ClaimMode::FallbackOnly)
    ));
    assert!(stored_title_authorized(
        Source::Generated,
        true,
        false,
        Some(ClaimMode::Generate)
    ));
    assert!(!stored_title_authorized(
        Source::Generated,
        true,
        false,
        Some(ClaimMode::FallbackOnly)
    ));
    assert!(!stored_title_authorized(
        Source::Fallback,
        false,
        false,
        Some(ClaimMode::Generate)
    ));
    assert!(!stored_title_authorized(
        Source::Fallback,
        true,
        false,
        None
    ));
}

#[test]
fn absent_title_refuses_any_settlement_metadata() {
    assert!(title_empty_metadata(false, false, false, false));
    assert!(!title_empty_metadata(true, false, false, false));
    assert!(!title_empty_metadata(false, true, false, false));
    assert!(!title_empty_metadata(false, false, true, false));
    assert!(!title_empty_metadata(false, false, false, true));
}

#[test]
fn only_a_stored_user_title_preserves_its_token() {
    assert_eq!(
        title_user_token(Some(Source::User), Some("exact-token")),
        Ok(Some("exact-token"))
    );
    assert_eq!(
        title_user_token(Some(Source::Generated), Some("foreign")),
        Err(())
    );
    assert_eq!(
        title_user_token(Some(Source::Fallback), Some("foreign")),
        Err(())
    );
    assert_eq!(
        title_user_token::<&str>(Some(Source::Fallback), None),
        Ok(None)
    );
    assert_eq!(title_user_token::<&str>(None, None), Ok(None));
}

#[test]
fn every_retained_lease_requires_a_recorded_attempt() {
    assert!(!title_attempted_lease(true, false));
    assert!(title_attempted_lease(true, true));
    assert!(title_attempted_lease(false, false));
    assert!(title_attempted_lease(false, true));
}
