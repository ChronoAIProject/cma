use super::*;

#[tokio::test]
async fn requested_placements_must_exist_and_remain_live() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let placement = fixture
        .definitions
        .create_placement(
            &fixture.public.trigger_id,
            &fixture.public.owner,
            "https://example.com/readme".into(),
            "README".into(),
        )
        .await
        .unwrap();
    let mut request = fixture.request("known-placement");
    request.placement_id = Some(placement.id.clone());
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
            .await
            .unwrap()
            .launch
            .placement_id,
        Some(placement.id.clone())
    );

    let mut unknown = fixture.request("unknown-placement");
    unknown.placement_id = Some(PlacementId("plc_unknown".into()));
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, unknown)
            .await,
        Err(LaunchServiceError::InvalidRequest(
            "placement_id is unavailable".into()
        ))
    );
    fixture
        .definitions
        .retire_placement(
            &fixture.public.trigger_id,
            &fixture.public.owner,
            &placement.id,
            "2026-09-05T00:03:00Z".into(),
        )
        .await
        .unwrap();
    let mut retired = fixture.request("retired-placement");
    retired.placement_id = Some(placement.id);
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, retired)
            .await,
        Err(LaunchServiceError::InvalidRequest(
            "placement_id is unavailable".into()
        ))
    );
    assert_eq!(fixture.stats().await.launches_total, 1);
}

#[tokio::test]
async fn launch_listing_is_owner_scoped_without_current_launch_authority() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let launch = fixture
        .service
        .create_or_resume(
            &fixture.caller,
            &fixture.public.public_id,
            fixture.request("listed-launch"),
        )
        .await
        .unwrap()
        .launch;
    let owner = Caller::new(SubjectId::new(VISITOR), Authorization::none());
    assert_eq!(
        fixture
            .service
            .list(&owner, &LaunchPageRequest::default())
            .await
            .unwrap()
            .items,
        vec![launch]
    );
    let other = Caller::new(SubjectId::new("other"), Authorization::none());
    assert!(fixture
        .service
        .list(&other, &LaunchPageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn request_bounds_and_requirement_identity_are_defensive() {
    let fixture = fixture(
        default_reuse(),
        VISITOR,
        false,
        false,
        vec![ServiceId::new("github"), ServiceId::new("slack")],
    )
    .await;
    for key in [
        String::new(),
        "has space".into(),
        "x".repeat(256),
        "snowman-\u{2603}".into(),
    ] {
        assert_eq!(
            fixture
                .service
                .create_or_resume(
                    &fixture.caller,
                    &fixture.public.public_id,
                    fixture.request(key),
                )
                .await
                .unwrap_err(),
            LaunchServiceError::InvalidIdempotencyKey
        );
    }
    fixture.broker.set(vec![
        requirement("slack", ServiceRequirementState::Satisfied),
        requirement("github", ServiceRequirementState::Satisfied),
    ]);
    assert!(matches!(
        fixture
            .service
            .create_or_resume(
                &fixture.caller,
                &fixture.public.public_id,
                fixture.request("wrong-order"),
            )
            .await,
        Err(LaunchServiceError::Corrupt(_))
    ));

    let mut invalid_start = StartLaunch {
        trust_confirmed_digest: None,
        acknowledgements: vec!["ok".into(); 33],
    };
    let launch_id = LaunchId::generate();
    assert!(matches!(
        fixture
            .service
            .start(&fixture.caller, &launch_id, invalid_start.clone())
            .await,
        Err(LaunchServiceError::InvalidRequest(_))
    ));
    invalid_start.acknowledgements = vec!["x".repeat(129)];
    assert!(matches!(
        fixture
            .service
            .start(&fixture.caller, &launch_id, invalid_start)
            .await,
        Err(LaunchServiceError::InvalidRequest(_))
    ));
}

#[tokio::test]
async fn maximum_visible_command_key_keeps_its_stored_hash_and_replays() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let request = fixture.request("!".repeat(255));
    let first = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request.clone())
        .await
        .unwrap();
    assert!(first.created);
    assert_eq!(first.launch.state, LaunchState::Draft);
    assert_eq!(
        first.launch.command_key_hash,
        "b4ec435cf3e901689c6a2625b4a5a8b0b435ed7f1022e8d81755960b85f0f923"
    );
    let second = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
        .await
        .unwrap();
    assert!(!second.created);
    assert_eq!(second.launch, first.launch);
}

#[tokio::test]
async fn command_key_refusal_precedes_referrer_validation() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let mut invalid = fixture.request("not a key");
    invalid.referrer_origin = Some("not a web origin".into());
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, invalid.clone())
            .await,
        Err(LaunchServiceError::InvalidIdempotencyKey)
    );
    invalid.idempotency_key = "valid-key".into();
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, invalid)
            .await,
        Err(LaunchServiceError::InvalidRequest(
            "referrer_origin is invalid".into()
        ))
    );
    assert_eq!(fixture.broker.calls(), 0);
}

#[tokio::test]
async fn parsed_referrer_checks_the_live_url_fields() {
    let fixture = fixture(default_reuse(), VISITOR, false, false, vec![]).await;
    let refused = [
        "ftp://example.com/",
        "https://visitor@example.com/",
        "https://:secret@example.com/",
        "https://example.com/private",
        "https://example.com/?",
        "https://example.com/#",
        "file:///tmp",
    ];
    for origin in refused {
        let mut request = fixture.request("refused-referrer");
        request.referrer_origin = Some(origin.into());
        assert_eq!(
            fixture
                .service
                .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
                .await,
            Err(LaunchServiceError::InvalidRequest(
                "referrer_origin is invalid".into()
            )),
            "{origin}",
        );
    }
    let mut request = fixture.request("refused-referrer");
    request.referrer_origin = Some(format!("https://example.com{}", " ".repeat(494)));
    assert_eq!(
        fixture
            .service
            .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
            .await,
        Err(LaunchServiceError::InvalidRequest(
            "referrer_origin is invalid".into()
        ))
    );
    assert_eq!(fixture.broker.calls(), 0);

    let mut request = fixture.request("valid-referrer");
    request.referrer_origin = Some(format!("HTTPS://example.com/{}", " ".repeat(492)));
    let result = fixture
        .service
        .create_or_resume(&fixture.caller, &fixture.public.public_id, request)
        .await
        .unwrap();
    assert!(result.created);
}
