use cma_core_store::agent_title_state::mutation::rules::{
    claim_identity, settlement, stored_title_authorized, title_attempted_lease,
    title_claim_columns, title_claim_millis, title_effect_binding, title_effect_bytes,
    title_effect_legacy_marker, title_empty_metadata, title_lease_namespace,
    title_projection_matches, title_regeneration_read, title_stored_claim_mode, title_user_token,
    ClaimIdentity, ClaimMode, Effect, Mutation, Settlement, Source, TitleClaimColumns,
    TitleClaimRecord, TitleLeaseNamespace, TitleProjection,
};

#[test]
fn retry_metadata_preserves_defaults_limits_and_durable_values() {
    use cma_core_store::agent_title_state::mutation::rules::title_retry_metadata;

    let defaults = title_retry_metadata::<i64>(Ok(None), Ok(None), Ok(None), 3).unwrap();
    assert_eq!(
        (defaults.attempts, defaults.next_at, defaults.settled),
        (0, None, false)
    );
    let exact = title_retry_metadata(Ok(Some(3)), Ok(Some(-1i64)), Ok(Some(true)), 3).unwrap();
    assert_eq!(
        (exact.attempts, exact.next_at, exact.settled),
        (3, Some(-1), true)
    );
    for count in [Ok(Some(-1)), Ok(Some(4)), Err(())] {
        assert!(title_retry_metadata::<i64>(count, Ok(None), Ok(None), 3).is_err());
    }
    assert!(title_retry_metadata::<i64>(Ok(None), Err(()), Ok(None), 3).is_err());
    assert!(title_retry_metadata::<i64>(Ok(None), Ok(None), Err(()), 3).is_err());
}

#[test]
fn a_claim_writes_its_count_and_next_time_as_an_open_retry() {
    use layer2_core::{
        ids::AgentId,
        sandbox::{AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest},
    };
    use mongodb::bson::{doc, DateTime};
    use std::time::{Duration, SystemTime};

    let request = AgentTitleClaimRequest::new(AgentId("agent-a".into()), "worker-a");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let mode = AgentTitleClaimMode::Generate;
    let claim = AgentTitleClaim::acquired(request, mode, now, now + Duration::from_secs(45));
    let row = cma_core_store::title_retry::claim_fields(&claim.with_attempts(2));
    assert_eq!(
        row,
        doc! {
            "title_attempt_count": 2_i64,
            "title_next_attempt_at": DateTime::from_millis(121_000),
            "title_settled": false,
        }
    );
    let read = cma_core_store::title_retry::read(&row).unwrap();
    assert_eq!((read.attempts, read.settled), (2, false));
}

#[test]
fn a_retry_row_accepts_only_its_own_stored_types() {
    use cma_core_store::title_retry::read;
    use layer2_core::sandbox::AgentTitleStoreError;
    use mongodb::bson::{doc, DateTime, Document};

    let at = DateTime::from_millis(121_000);
    let parts = |row: &Document| read(row).map(|row| (row.attempts, row.next_at, row.settled));
    // The row that each accepted value gives. Every other type is refused.
    let empty = (0, None, false);
    let count = [
        ("Null", empty),
        ("Int32", (2, None, false)),
        ("Int64", (3, None, false)),
    ];
    let next = [("Null", empty), ("DateTime", (0, Some(at), false))];
    let settled = [("Null", empty), ("false", empty), ("true", (0, None, true))];
    for (field, accepted) in [
        ("title_attempt_count", &count[..]),
        ("title_next_attempt_at", &next[..]),
        ("title_settled", &settled[..]),
    ] {
        for (name, value) in super::bson_values::every_value() {
            let expected = accepted.iter().find(|(accepted, _)| *accepted == name);
            let expected = expected.map_or(Err(AgentTitleStoreError::Corrupt), |(_, row)| Ok(*row));
            assert_eq!(parts(&doc! { field: value }), expected, "{field} {name}");
        }
    }

    let full = doc! {
        "title_attempt_count": 3_i64,
        "title_next_attempt_at": at,
        "title_settled": true,
    };
    assert_eq!(parts(&full), Ok((3, Some(at), true)));
    for (missing, expected) in [
        ("title_attempt_count", (0, Some(at), true)),
        ("title_next_attempt_at", (3, None, true)),
        ("title_settled", (3, Some(at), false)),
    ] {
        let mut row = full.clone();
        row.remove(missing);
        assert_eq!(parts(&row), Ok(expected), "{missing}");
    }
}

#[test]
fn only_an_ordinary_fallback_keeps_title_retries_open() {
    use cma_core_store::agent_title_state::mutation::rules::title_completion_settled;

    assert!(!title_completion_settled(Source::Fallback, false));
    assert!(title_completion_settled(Source::Fallback, true));
    assert!(title_completion_settled(Source::Generated, false));
    assert!(title_completion_settled(Source::Generated, true));
    assert!(title_completion_settled(Source::User, false));
    assert!(title_completion_settled(Source::User, true));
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
fn live_title_claim_reuse_requires_exact_holder_and_token() {
    use cma_core_store::agent_title_state::mutation::rules::title_request_identity;

    assert!(title_request_identity(
        "worker", "lease-a", "worker", "lease-a"
    ));
    assert!(!title_request_identity(
        "worker", "lease-a", "worker", "lease-b"
    ));
    assert!(!title_request_identity(
        "worker", "lease-a", "Worker", "lease-a"
    ));
}

#[test]
fn only_completed_claims_may_have_a_user_token_without_other_fields() {
    let partial = || TitleClaimColumns::<i64> {
        holder: None,
        token: Some("user-command".into()),
        mode: None,
        acquired: None,
        expires: None,
    };
    assert!(matches!(
        title_claim_columns(true, partial()),
        Ok(TitleClaimRecord::UserToken(token)) if token == "user-command"
    ));
    assert!(title_claim_columns(false, partial()).is_err());
    let mut mixed = partial();
    mixed.acquired = Some(1_000);
    assert!(title_claim_columns(true, mixed).is_err());
    for invalid in [String::new(), "é".repeat(129)] {
        let mut columns = partial();
        columns.token = Some(invalid);
        assert!(title_claim_columns(true, columns).is_err());
    }
}

#[test]
fn stored_claim_requires_exact_interval_mode_and_bounded_credentials() {
    assert_eq!(
        title_stored_claim_mode("worker", "id", "generate", 1_000, 46_000, 45_000),
        Some(ClaimMode::Generate)
    );
    let fallback = |holder: &str, end| {
        title_stored_claim_mode(holder, "id", "fallback_only", 1_000, end, 45_000)
    };
    assert_eq!(fallback("worker", 46_000), Some(ClaimMode::FallbackOnly));
    assert_eq!(fallback("\u{2003}\u{a0}", 46_000), None);
    assert_eq!(fallback(&"é".repeat(129), 46_000), None);
    assert_eq!(fallback("worker", 45_999), None);
    assert_eq!(
        title_stored_claim_mode("worker", "id", "generate", i64::MIN, i64::MAX, 45_000),
        None
    );
    assert_eq!(
        title_stored_claim_mode("worker", "id", "Generate", 1_000, 46_000, 45_000),
        None
    );
}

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

#[test]
fn retained_effect_never_falls_back_when_custody_is_missing() {
    use cma_core_store::agent_title_state::effect::{read, CUSTODY, FLOOR};
    use layer2_core::sandbox::{AgentTitleEffectState, AgentTitleStoreError};
    use mongodb::bson::{doc, Bson};

    assert!(matches!(read(&doc! {}), Ok(AgentTitleEffectState::Legacy)));
    assert!(matches!(
        read(&doc! { FLOOR: 1_i32, CUSTODY: Bson::Null }),
        Ok(AgentTitleEffectState::Ready)
    ));
    for malformed in [
        doc! { FLOOR: 2_i32 },
        doc! { FLOOR: 2_i32, CUSTODY: Bson::Null },
        doc! { FLOOR: 1_i64, CUSTODY: Bson::Null },
        doc! { CUSTODY: Bson::Null },
    ] {
        assert!(matches!(
            read(&malformed),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
}

#[test]
fn unresolved_marker_requires_exactly_two_fields() {
    use cma_core_store::agent_title_state::effect::{legacy_unknown_fields, read, CUSTODY};
    use layer2_core::sandbox::{AgentTitleEffectState, AgentTitleStoreError};

    let original = legacy_unknown_fields();
    assert!(matches!(
        read(&original),
        Ok(AgentTitleEffectState::LegacyUnknown)
    ));
    let mut extended = original;
    extended
        .get_document_mut(CUSTODY)
        .unwrap()
        .insert("other", true);
    assert!(matches!(
        read(&extended),
        Err(AgentTitleStoreError::Corrupt)
    ));
    assert!(!title_effect_legacy_marker(2, None, Some(true)));
    assert!(!title_effect_legacy_marker(2, Some(1), Some(false)));
    assert!(!title_effect_legacy_marker(3, Some(1), Some(true)));
    assert!(title_effect_legacy_marker(2, Some(1), Some(true)));
}

#[test]
fn title_custody_size_accepts_the_limit_and_refuses_the_next_byte() {
    assert!(title_effect_bytes(4095));
    assert!(title_effect_bytes(4096));
    assert!(!title_effect_bytes(4097));
}

#[test]
fn retained_effect_requires_exact_agent_and_record_version() {
    assert!(title_effect_binding(1, "agt-one", Some("agt-one")));
    assert!(!title_effect_binding(2, "agt-one", Some("agt-one")));
    assert!(!title_effect_binding(1, "agt-one", Some("agt-two")));
    assert!(!title_effect_binding(1, "agt-one", None));
}

#[test]
fn only_a_fallback_title_can_read_regeneration_custody() {
    assert!(title_regeneration_read(Some(Source::Fallback)));
    assert!(!title_regeneration_read(Some(Source::User)));
    assert!(!title_regeneration_read(Some(Source::Generated)));
    assert!(!title_regeneration_read(None));
}

#[test]
fn fallback_regeneration_decodes_the_original_document_or_refuses_its_type() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_regeneration_envelope, RegenerationLeaseField,
    };
    use mongodb::bson::doc;

    let fallback = Some(Source::Fallback);
    assert_eq!(
        title_regeneration_envelope(fallback, RegenerationLeaseField::<u64>::Malformed),
        Err(())
    );
    assert_eq!(
        title_regeneration_envelope(fallback, RegenerationLeaseField::<u64>::Empty),
        Ok(None)
    );
    let document = doc! { "title_lease_token": "retained-token" };
    let result = title_regeneration_envelope(fallback, RegenerationLeaseField::Document(&document));
    assert!(std::ptr::eq(result.unwrap().unwrap(), &document));
    for source in [None, Some(Source::User), Some(Source::Generated)] {
        assert_eq!(
            title_regeneration_envelope(source, RegenerationLeaseField::Document(&document)),
            Ok(None)
        );
        assert_eq!(
            title_regeneration_envelope(source, RegenerationLeaseField::<u64>::Malformed),
            Ok(None)
        );
    }
}

#[test]
fn regeneration_writes_and_fences_the_exact_nested_lease() {
    assert_eq!(
        title_lease_namespace(true),
        TitleLeaseNamespace::Regeneration {
            parent: "title_regeneration_lease"
        }
    );
    assert_eq!(
        title_lease_namespace(false),
        TitleLeaseNamespace::Ordinary {
            clear: "title_regeneration_lease"
        }
    );
}

#[test]
fn claim_timestamps_keep_the_exact_signed_millisecond_limit() {
    assert_eq!(title_claim_millis(0), Some(0));
    assert_eq!(title_claim_millis(i64::MAX as u128), Some(i64::MAX));
    assert_eq!(title_claim_millis(i64::MAX as u128 + 1), None);
    assert_eq!(title_claim_millis(u128::MAX), None);
}

#[test]
fn initial_title_metadata_uses_user_authority_and_original_creation_time() {
    use cma_core_store::agent_title_state::mutation::rules::initial_title_metadata;

    let created = "1970-01-01T00:00:01Z";
    let initial = initial_title_metadata(Some("Initial name"), created);
    assert_eq!(
        (initial.title, initial.source, initial.set_at),
        (Some("Initial name"), Some("user"), Some(created)),
    );
    let empty = initial_title_metadata(None, "bad date");
    assert_eq!(
        (empty.title, empty.source, empty.set_at),
        (None, None, None)
    );
}

#[test]
fn ordinary_agent_writes_cannot_replace_retained_title_fields() {
    use cma_core_store::agent_title_state::preserve_title_fields;
    use mongodb::bson::{doc, Bson};

    let mut replacement = doc! {"revision": 7_i64, "title_note": "unrelated"};
    for field in [
        "title",
        "title_effect_floor",
        "title_effect_custody",
        "title_attempt_count",
        "title_next_attempt_at",
        "title_settled",
        "title_regeneration_lease",
        "title_source",
        "title_set_at",
        "title_attempted",
        "title_lease_holder",
        "title_lease_token",
        "title_lease_mode",
        "title_lease_acquired_at",
        "title_lease_expires_at",
        "title_commit_holder",
        "title_commit_token",
        "title_commit_mode",
        "title_commit_acquired_at",
        "title_commit_expires_at",
    ] {
        replacement.insert(field, Bson::Null);
    }
    preserve_title_fields(&mut replacement);
    assert_eq!(
        replacement,
        doc! {"revision": 7_i64, "title_note": "unrelated"}
    );
}

#[test]
fn claim_projection_retains_every_coordinate() {
    use cma_core_store::agent_title_state::mutation::rules::title_claim_identity_parts;

    let exact =
        title_claim_identity_parts("worker-a", "token-b", ClaimMode::FallbackOnly, -1, 45_000);
    assert_eq!(exact.holder, "worker-a");
    assert_eq!(exact.token, "token-b");
    assert_eq!(exact.mode, ClaimMode::FallbackOnly);
    assert_eq!((exact.acquired_ms, exact.expires_ms), (-1, 45_000));
}

#[test]
fn only_the_exact_completed_claim_can_replay() {
    use cma_core_store::agent_title_state::mutation::rules::title_completed_claim_matches;

    let original = claim();
    assert!(!title_completed_claim_matches(None, &original));
    assert!(title_completed_claim_matches(Some(&original), &original));
    let other = ClaimIdentity {
        token: "other",
        ..original
    };
    assert!(!title_completed_claim_matches(Some(&other), &original));
}

#[test]
fn claim_modes_keep_the_historical_storage_names() {
    use cma_core_store::agent_title_state::mutation::rules::title_claim_mode_name;

    assert_eq!(title_claim_mode_name(ClaimMode::Generate), "generate");
    assert_eq!(
        title_claim_mode_name(ClaimMode::FallbackOnly),
        "fallback_only"
    );
}

#[test]
fn optional_title_columns_distinguish_absence_payload_and_corruption() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_optional_column, TitleOptionalColumn,
    };

    assert_eq!(
        title_optional_column::<i64>(TitleOptionalColumn::Absent),
        Ok(None)
    );
    assert_eq!(
        title_optional_column(TitleOptionalColumn::Value(-7_i64)),
        Ok(Some(-7))
    );
    assert_eq!(
        title_optional_column::<i64>(TitleOptionalColumn::Malformed),
        Err(())
    );
    assert_eq!(
        title_optional_column(TitleOptionalColumn::Value(String::new())),
        Ok(Some(String::new()))
    );
}

#[test]
fn claim_names_preserve_both_disjoint_namespaces() {
    use cma_core_store::agent_title_state::mutation::rules::title_claim_field_names;
    let lease = title_claim_field_names(false);
    assert_eq!(
        (
            lease.holder,
            lease.token,
            lease.mode,
            lease.acquired_at,
            lease.expires_at
        ),
        (
            "title_lease_holder",
            "title_lease_token",
            "title_lease_mode",
            "title_lease_acquired_at",
            "title_lease_expires_at"
        )
    );
    let commit = title_claim_field_names(true);
    assert_eq!(
        (
            commit.holder,
            commit.token,
            commit.mode,
            commit.acquired_at,
            commit.expires_at
        ),
        (
            "title_commit_holder",
            "title_commit_token",
            "title_commit_mode",
            "title_commit_acquired_at",
            "title_commit_expires_at"
        )
    );
}

#[test]
fn claim_columns_clear_in_original_order() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_claim_field_names, title_claim_field_order,
    };
    let commit = title_claim_field_order(title_claim_field_names(true));
    assert_eq!(
        commit,
        [
            "title_commit_holder",
            "title_commit_token",
            "title_commit_mode",
            "title_commit_acquired_at",
            "title_commit_expires_at"
        ]
    );
    let lease = title_claim_field_order(title_claim_field_names(false));
    assert_eq!(
        lease,
        [
            "title_lease_holder",
            "title_lease_token",
            "title_lease_mode",
            "title_lease_acquired_at",
            "title_lease_expires_at"
        ]
    );
}

#[test]
fn completion_metadata_keeps_the_original_wire_fields() {
    use cma_core_store::agent_title_state::mutation::rules::title_completion_metadata;
    for (source, expected) in [
        (Source::User, "user"),
        (Source::Fallback, "fallback"),
        (Source::Generated, "generated"),
    ] {
        let plan = title_completion_metadata("Title", source, "timestamp", "operation");
        assert_eq!((plan.title_field, plan.title), ("title", "Title"));
        assert_eq!((plan.source_field, plan.source), ("title_source", expected));
        assert_eq!(
            (plan.set_at_field, plan.set_at),
            ("title_set_at", "timestamp")
        );
        assert_eq!(
            (plan.token_field, plan.token),
            ("title_commit_token", "operation")
        );
    }
}

#[test]
fn claim_write_keeps_bson_field_order_and_original_values() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_claim_field_names, title_claim_identity_parts, title_claim_write_plan,
        ClaimFieldValue,
    };
    use ClaimFieldValue::{Millis, Text};

    let identity =
        title_claim_identity_parts("worker-a", "token-b", ClaimMode::FallbackOnly, -5, 44_995);
    assert_eq!(
        title_claim_write_plan(title_claim_field_names(false), identity),
        [
            ("title_lease_holder", Text("worker-a")),
            ("title_lease_token", Text("token-b")),
            ("title_lease_mode", Text("fallback_only")),
            ("title_lease_acquired_at", Millis(-5)),
            ("title_lease_expires_at", Millis(44_995)),
        ]
    );
    assert_eq!(
        title_claim_write_plan(title_claim_field_names(true), identity),
        [
            ("title_commit_holder", Text("worker-a")),
            ("title_commit_token", Text("token-b")),
            ("title_commit_mode", Text("fallback_only")),
            ("title_commit_acquired_at", Millis(-5)),
            ("title_commit_expires_at", Millis(44_995)),
        ]
    );
}

#[test]
fn absent_title_is_null_and_present_text_is_exact() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_optional_text, TitleOptionalText,
    };

    assert_eq!(title_optional_text(None), TitleOptionalText::Null);
    assert_eq!(title_optional_text(Some("")), TitleOptionalText::Text(""));
    assert_eq!(title_optional_text(Some("é")), TitleOptionalText::Text("é"));
}

#[test]
fn title_effect_wire_keeps_floor_and_exact_nullable_marker() {
    use cma_core_store::agent_title_state::effect::{initial_fields, legacy_unknown_fields};
    use mongodb::bson::{doc, serialize_to_vec};

    let initial = doc! {"title_effect_floor":1_i32,"title_effect_custody":null};
    let unresolved = doc! {"title_effect_floor":2_i32,
    "title_effect_custody":{"version":1_i32,"legacy_unresolved":true}};
    assert_eq!(
        serialize_to_vec(&initial_fields()).unwrap(),
        serialize_to_vec(&initial).unwrap()
    );
    assert_eq!(
        serialize_to_vec(&legacy_unknown_fields()).unwrap(),
        serialize_to_vec(&unresolved).unwrap()
    );
}

#[test]
fn mutation_accessors_keep_exact_user_and_automatic_values() {
    use cma_core_store::agent_title_state::mutation::{
        CompletionProof, TitleMutation, TitleOutcome,
    };
    use layer2_core::{
        ids::AgentId,
        sandbox::{
            AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest,
            AgentTitleSource, SetAgentTitleOutcome,
        },
    };
    use std::time::{Duration, SystemTime};

    let id = AgentId("agent-a".into());
    let title = AgentTitle::new("Original title").unwrap();
    let user = TitleMutation::User {
        id: id.clone(),
        title: title.clone(),
        set_at: "1970-01-01T00:00:01Z".into(),
        operation_token: "operation-token".into(),
    };
    assert_eq!(user.id(), &id);
    assert_eq!(user.title(), &title);
    assert_eq!(user.source(), AgentTitleSource::User);
    assert_eq!(user.set_at(), "1970-01-01T00:00:01Z");
    assert!(matches!(user.proof(), CompletionProof::User(token) if token == "operation-token"));
    assert!(matches!(
        user.success_outcome(),
        TitleOutcome::User(SetAgentTitleOutcome::Set)
    ));
    assert_eq!(
        user.completion_fields()
            .get_str("title_commit_token")
            .unwrap(),
        "operation-token"
    );

    let request = AgentTitleClaimRequest::new(id.clone(), "worker-a");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let claim = AgentTitleClaim::acquired(
        request,
        AgentTitleClaimMode::Generate,
        now,
        now + Duration::from_secs(45),
    );
    let automatic = TitleMutation::Automatic {
        claim: claim.clone(),
        title: title.clone(),
        source: AgentTitleSource::Generated,
        set_at: "1970-01-01T00:00:02Z".into(),
    };
    assert_eq!(automatic.id(), &id);
    assert_eq!(automatic.title(), &title);
    assert_eq!(automatic.source(), AgentTitleSource::Generated);
    assert_eq!(automatic.set_at(), "1970-01-01T00:00:02Z");
    assert!(matches!(automatic.proof(), CompletionProof::Automatic(observed) if observed == claim));
    assert!(matches!(
        automatic.success_outcome(),
        TitleOutcome::Automatic(true)
    ));
    assert_eq!(
        automatic
            .completion_fields()
            .get_str("title_commit_token")
            .unwrap(),
        claim.token()
    );
}

#[test]
fn title_sources_and_claim_modes_keep_their_meaning() {
    use layer2_core::sandbox::{AgentTitleClaimMode, AgentTitleSource};

    for (stored, expected) in [
        (AgentTitleSource::User, Source::User),
        (AgentTitleSource::Generated, Source::Generated),
        (AgentTitleSource::Fallback, Source::Fallback),
    ] {
        assert_eq!(Source::from(stored), expected);
        assert_eq!(AgentTitleSource::from(expected), stored);
    }
    for (stored, expected) in [
        (AgentTitleClaimMode::Generate, ClaimMode::Generate),
        (AgentTitleClaimMode::FallbackOnly, ClaimMode::FallbackOnly),
    ] {
        assert_eq!(ClaimMode::from(stored), expected);
        assert_eq!(AgentTitleClaimMode::from(expected), stored);
    }
}

#[test]
fn a_title_and_its_claim_come_back_with_the_same_source_and_mode() {
    use cma_core_store::agent_title_state::{
        automatic_completion_fields, claim_fields, read_title_state, user_completion_fields,
    };
    use layer2_core::sandbox::{
        AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest, AgentTitleSource,
        AgentTitleStoreError,
    };
    use std::time::{Duration, SystemTime};

    let untitled = super::retained_decisions::agent();
    let mut titled = untitled.clone();
    titled.title = Some("Kept title".into());
    let title = AgentTitle::new("Kept title").unwrap();
    let set_at = "2026-09-05T00:00:09Z";
    let request = AgentTitleClaimRequest::new(untitled.id.clone(), "worker-a");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let claimed = |mode| AgentTitleClaim::acquired(request.clone(), mode, now, now + request.ttl());

    for (mode, name) in [
        (AgentTitleClaimMode::Generate, "generate"),
        (AgentTitleClaimMode::FallbackOnly, "fallback_only"),
    ] {
        let row = claim_fields(&claimed(mode), false);
        assert_eq!(row.get_str("title_lease_mode").unwrap(), name);
        let lease = read_title_state(&row, &untitled).unwrap().lease.unwrap();
        assert_eq!(lease.to_claim(&request), claimed(mode));
    }

    for (source, source_name, mode) in [
        (
            AgentTitleSource::Generated,
            "generated",
            AgentTitleClaimMode::Generate,
        ),
        (
            AgentTitleSource::Fallback,
            "fallback",
            AgentTitleClaimMode::Generate,
        ),
        (
            AgentTitleSource::Fallback,
            "fallback",
            AgentTitleClaimMode::FallbackOnly,
        ),
    ] {
        let claim = claimed(mode);
        let mut row = claim_fields(&claim, false);
        row.extend(automatic_completion_fields(&claim, &title, source, set_at));
        assert_eq!(row.get_str("title_source").unwrap(), source_name);
        let state = read_title_state(&row, &titled).unwrap();
        assert_eq!(state.stored.as_ref().unwrap().source, source);
        assert_eq!(state.completed_claim.unwrap().to_claim(&request), claim);
    }

    // A claim that may not call a model cannot have produced a generated title.
    let claim = claimed(AgentTitleClaimMode::FallbackOnly);
    let mut row = claim_fields(&claim, false);
    row.extend(automatic_completion_fields(
        &claim,
        &title,
        AgentTitleSource::Generated,
        set_at,
    ));
    assert!(matches!(
        read_title_state(&row, &titled),
        Err(AgentTitleStoreError::Corrupt)
    ));

    let row = user_completion_fields(&title, set_at, "operation-token");
    let state = read_title_state(&row, &titled).unwrap();
    assert_eq!(state.stored.unwrap().source, AgentTitleSource::User);
    assert_eq!(state.user_commit_token.as_deref(), Some("operation-token"));
    assert!(state.completed_claim.is_none());
}

#[test]
fn a_settled_change_reports_its_own_answer() {
    use cma_core_store::agent_title_state::mutation::rules::{
        title_settlement_outcome, TitleOutcomeData,
    };

    assert!(title_settlement_outcome(Settlement::Proceed, 5).is_none());
    assert!(matches!(
        title_settlement_outcome(Settlement::AlreadySet, 5),
        Some(TitleOutcomeData::User(5))
    ));
    for completed in [false, true] {
        assert!(matches!(
            title_settlement_outcome(Settlement::Automatic(completed), 5),
            Some(TitleOutcomeData::Automatic(reported)) if reported == completed
        ));
    }
}

#[test]
fn every_effect_state_keeps_its_meaning() {
    use cma_core_store::agent_title_state::effect::{
        encode, initial_fields, legacy_unknown_fields, read, CUSTODY, FLOOR,
    };
    use layer2_core::ids::AgentId;
    use layer2_core::sandbox::{
        AgentTitle, AgentTitleEffect, AgentTitleEffectIntent, AgentTitleEffectState,
        AgentTitleStoreError,
    };
    use mongodb::bson::{doc, Bson};

    let evidence = |result: Option<&str>| AgentTitleEffect {
        version: 1,
        intent: AgentTitleEffectIntent {
            agent_id: AgentId("agent-a".into()),
            nonce: "00000000-0000-4000-8000-000000000001".into(),
            holder: "worker-a".into(),
            claim_token: "claim-a".into(),
            acquired_ms: 1_000,
            expires_ms: 46_000,
            turn_sequence: 1,
            transcript_digest: "a".repeat(64),
            request_digest: "b".repeat(64),
            strategy: "model".into(),
        },
        result: result.map(|title| AgentTitle::new(title).unwrap()),
    };
    let retained = |effect: &AgentTitleEffect| {
        doc! {"_id": "agent-a", FLOOR: 2, CUSTODY: encode(effect).unwrap()}
    };

    // Every stored form is read as its own state, and every state reaches the rule as its own value.
    let state = read(&doc! {}).unwrap();
    assert!(matches!(state, AgentTitleEffectState::Legacy));
    assert!(matches!(Effect::from(&state), Effect::Legacy));
    let state = read(&initial_fields()).unwrap();
    assert!(matches!(state, AgentTitleEffectState::Ready));
    assert!(matches!(Effect::from(&state), Effect::Ready));
    let state = read(&legacy_unknown_fields()).unwrap();
    assert!(matches!(state, AgentTitleEffectState::LegacyUnknown));
    assert!(matches!(Effect::from(&state), Effect::Unresolved));
    let state = read(&retained(&evidence(None))).unwrap();
    assert!(matches!(&state, AgentTitleEffectState::Retained(effect) if effect.result.is_none()));
    assert!(matches!(Effect::from(&state), Effect::Unresolved));
    let state = read(&retained(&evidence(Some("Accepted title")))).unwrap();
    assert!(matches!(
        Effect::from(&state),
        Effect::Accepted("Accepted title")
    ));

    for corrupt in [
        doc! {FLOOR: 1},
        doc! {CUSTODY: Bson::Null},
        doc! {FLOOR: 2, CUSTODY: Bson::Null},
        doc! {FLOOR: 3, CUSTODY: Bson::Null},
        doc! {FLOOR: 1, CUSTODY: {}},
        doc! {FLOOR: 1, CUSTODY: "text"},
    ] {
        assert!(
            matches!(read(&corrupt), Err(AgentTitleStoreError::Corrupt)),
            "{corrupt}"
        );
    }
}

/// One value of every type that BSON can store.
fn every_stored_type() -> Vec<(&'static str, mongodb::bson::Bson)> {
    use mongodb::bson::{
        doc, oid::ObjectId, spec::BinarySubtype, Binary, Bson, DateTime, Decimal128,
        JavaScriptCodeWithScope, Regex, Timestamp,
    };

    let id = ObjectId::from_bytes([1; 12]);
    let pointer =
        serde_json::json!({"$dbPointer": {"$ref": "db.agents", "$id": {"$oid": id.to_hex()}}});
    let stored: Vec<(&str, Bson)> = vec![
        ("double", Bson::Double(1.0)),
        ("string", Bson::String("user".into())),
        ("array", Bson::Array(vec![Bson::Int32(1)])),
        (
            "document",
            Bson::Document(doc! {"version": 1, "legacy_unresolved": true}),
        ),
        ("boolean", Bson::Boolean(true)),
        ("null", Bson::Null),
        (
            "regex",
            Bson::RegularExpression(Regex {
                pattern: "user".try_into().unwrap(),
                options: "".try_into().unwrap(),
            }),
        ),
        ("code", Bson::JavaScriptCode("user".into())),
        (
            "scoped code",
            Bson::JavaScriptCodeWithScope(JavaScriptCodeWithScope {
                code: "user".into(),
                scope: doc! {},
            }),
        ),
        ("int32", Bson::Int32(1)),
        ("int64", Bson::Int64(1)),
        (
            "timestamp",
            Bson::Timestamp(Timestamp {
                time: 1,
                increment: 0,
            }),
        ),
        (
            "binary",
            Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: b"user".to_vec(),
            }),
        ),
        ("object id", Bson::ObjectId(id)),
        ("time", Bson::DateTime(DateTime::from_millis(1_000))),
        ("symbol", Bson::Symbol("user".into())),
        ("decimal", Bson::Decimal128(Decimal128::from_bytes([0; 16]))),
        ("undefined", Bson::Undefined),
        ("greatest", Bson::MaxKey),
        ("least", Bson::MinKey),
        ("pointer", serde_json::from_value(pointer).unwrap()),
    ];
    // Each value has its own type, so none of the 21 types is missing.
    let types: std::collections::BTreeSet<_> = stored
        .iter()
        .map(|(_, value)| value.element_type() as u8)
        .collect();
    assert_eq!((stored.len(), types.len()), (21, 21));
    stored
}

#[test]
fn each_stored_type_is_read_by_its_column() {
    use cma_core_store::agent_title_state::{
        automatic_completion_fields, claim_fields, effect, read_title_state, user_completion_fields,
    };
    use layer2_core::sandbox::{
        AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest,
        AgentTitleEffectState, AgentTitleSource, AgentTitleStoreError,
    };
    use mongodb::bson::{doc, Bson, Document};
    use std::time::{Duration, SystemTime};

    let stored_types = every_stored_type();
    // The types that a column accepts, each stored alone into a row that is valid with one of them.
    let accepted =
        |row: &Document, field: &str, accepts: &dyn Fn(&Document) -> bool| -> Vec<&str> {
            stored_types
                .iter()
                .filter(|(_, value)| {
                    let mut stored = row.clone();
                    stored.insert(field, value.clone());
                    accepts(&stored)
                })
                .map(|(name, _)| *name)
                .collect()
        };
    let untitled = super::retained_decisions::agent();
    let mut titled = untitled.clone();
    titled.title = Some("user".into());
    let read = |row: &Document, agent| match read_title_state(row, agent) {
        Ok(state) => Some(state),
        Err(AgentTitleStoreError::Corrupt) => None,
        Err(error) => panic!("{error:?}"),
    };
    let without_title = |row: &Document| read(row, &untitled).is_some();
    let with_title = |row: &Document| read(row, &titled).is_some();
    let empty = doc! {};
    let title = AgentTitle::new("user").unwrap();
    let set_at = "2026-09-05T00:00:09Z";

    // The title itself.
    let user = user_completion_fields(&title, set_at, "operation-token");
    assert_eq!(accepted(&user, "title", &with_title), ["string"]);
    assert_eq!(accepted(&empty, "title", &without_title), ["null"]);
    // The attempt flag is never null, and it is kept as stored.
    assert_eq!(
        accepted(&empty, "title_attempted", &without_title),
        ["boolean"]
    );
    for attempted in [false, true] {
        let state = read(&doc! {"title_attempted": attempted}, &untitled).unwrap();
        assert_eq!(state.attempted, attempted);
    }
    assert!(!read(&empty, &untitled).unwrap().attempted);
    // A text column: "user" is the name of a source.
    assert_eq!(
        accepted(&user, "title_source", &with_title),
        ["string", "null"]
    );
    // A time column is absent as null, and its time completes a claim.
    let request = AgentTitleClaimRequest::new(untitled.id.clone(), "worker-a");
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    let claim = AgentTitleClaim::acquired(
        request.clone(),
        AgentTitleClaimMode::Generate,
        now,
        now + request.ttl(),
    );
    let leased = claim_fields(&claim, false);
    let acquired = "title_lease_acquired_at";
    assert_eq!(accepted(&empty, acquired, &without_title), ["null"]);
    assert_eq!(accepted(&leased, acquired, &without_title), ["time"]);
    // The regeneration lease below a fallback title.
    let mut fallback = claim_fields(&claim, false);
    fallback.extend(automatic_completion_fields(
        &claim,
        &title,
        AgentTitleSource::Fallback,
        set_at,
    ));
    let regeneration = "title_regeneration_lease";
    assert_eq!(
        accepted(&fallback, regeneration, &with_title),
        ["document", "null"]
    );
    let mut regenerating = fallback.clone();
    regenerating.extend(claim_fields(&claim, true));
    let lease = read(&regenerating, &titled).unwrap().lease.unwrap();
    assert_eq!(lease.to_claim(&request), claim);
    // The floor and the custody of an effect.
    let effect_read = |row: &Document| match effect::read(row) {
        Ok(state) => Some(state),
        Err(AgentTitleStoreError::Corrupt) => None,
        Err(error) => panic!("{error:?}"),
    };
    let ready = |row: &Document| matches!(effect_read(row), Some(AgentTitleEffectState::Ready));
    let unknown =
        |row: &Document| matches!(effect_read(row), Some(AgentTitleEffectState::LegacyUnknown));
    let known = |row: &Document| effect_read(row).is_some();
    let nothing = doc! {effect::CUSTODY: Bson::Null};
    assert_eq!(accepted(&nothing, effect::FLOOR, &ready), ["int32"]);
    assert_eq!(accepted(&nothing, effect::FLOOR, &known), ["int32"]);
    let first = doc! {effect::FLOOR: 1};
    assert_eq!(accepted(&first, effect::CUSTODY, &ready), ["null"]);
    assert_eq!(accepted(&first, effect::CUSTODY, &known), ["null"]);
    let second = doc! {effect::FLOOR: 2};
    assert_eq!(accepted(&second, effect::CUSTODY, &unknown), ["document"]);
    assert_eq!(accepted(&second, effect::CUSTODY, &known), ["document"]);
}
