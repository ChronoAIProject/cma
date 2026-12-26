use crate::{error, hash, labels, rejects, strict, uuid4, wire};
use cma_types::{admission::CapacityKind, ids::*, *};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn opaque_identifiers() {
    macro_rules! check {
        ($id:ident) => {{
            let a = $id("a".into());
            let b = $id("b".into());
            assert!(a < b && a.cmp(&b).is_lt());
            assert_eq!(a.partial_cmp(&a), Some(std::cmp::Ordering::Equal));
            assert_eq!(hash(&a), hash("a"));
            assert_eq!(format!("{a:?}"), concat!(stringify!($id), "(\"a\")"));
            for s in ["", "a", " \n\"🦀", &"x".repeat(4096)] {
                let value = $id(s.into());
                wire(&value, &serde_json::to_string(s).unwrap());
                assert_eq!(value.0, s);
                assert_eq!(value.as_str(), s);
                assert_eq!(value.to_string(), s);
            }
            rejects::<$id>(&["1", "[]", r#"{"id":"a"}"#]);
        }};
        ($id:ident,$prefix:literal) => {{
            check!($id);
            let first = $id::generate();
            uuid4(first.as_str(), $prefix);
            assert_ne!(first, $id::generate());
        }};
    }
    check!(SubjectId);
    check!(ServiceId);
    check!(SkillId);
    for s in ["", "  ", "fake", "\0"] {
        assert_eq!(SubjectId::new(s), SubjectId(s.into()));
        assert_eq!(ServiceId::new(s), ServiceId(s.into()));
        assert_eq!(SkillId::new(s), SkillId(s.into()));
    }
    assert_eq!(cma_types::DELETED_ACCOUNT_SUBJECT, "deleted-account");
    wire(
        &SubjectId::new(DELETED_ACCOUNT_SUBJECT),
        r#""deleted-account""#,
    );
    check!(SandboxCommandId, "scmd_");
    check!(SandboxId, "sbx_");
    check!(WorkspaceId, "wks_");
    check!(WorktreeId, "wkt_");
    check!(AgentId, "agt_");
    check!(AgentCommandId, "cmd_");
    check!(AgentResponseId, "resp_");
    check!(AgentProfileId, "agp_");
    check!(WorkspaceProfileId, "wkp_");
    check!(SandboxProfileId, "sbp_");
    check!(TriggerId, "trg_");
    check!(PublicTriggerId, "pub_");
    check!(PlacementId, "plc_");
    check!(LaunchId, "lch_");
    check!(GuildShareId, "gsh_");
    check!(GuildLaunchGrantId, "ggr_");
    check!(GuildLaunchUseId, "glu_");
    check!(ServiceHandoffId, "hnd_");
}

#[test]
fn utc_seconds_and_calendar() {
    let nano = Duration::from_nanos(1);
    assert_eq!(rfc3339_at(UNIX_EPOCH - nano), "1970-01-01T00:00:00Z");
    for (seconds, expected) in [
        (0, "1970-01-01T00:00:00Z"),
        (1, "1970-01-01T00:00:01Z"),
        (86399, "1970-01-01T23:59:59Z"),
        (86400, "1970-01-02T00:00:00Z"),
        (365 * 86400, "1971-01-01T00:00:00Z"),
        (19782 * 86400, "2024-02-29T00:00:00Z"),
        (20677 * 86400, "2026-08-12T00:00:00Z"),
        (4102444799, "2099-12-31T23:59:59Z"),
        (253402300799, "9999-12-31T23:59:59Z"),
    ] {
        let t = UNIX_EPOCH + Duration::from_secs(seconds);
        assert_eq!(rfc3339_at(t), expected);
        assert_eq!(rfc3339_at(t + Duration::from_nanos(999_999_999)), expected);
        assert_eq!(seconds_from_rfc3339(expected), Some(seconds));
    }
    assert_eq!(
        rfc3339_at(UNIX_EPOCH + Duration::from_secs(253402300800)),
        "10000-01-01T00:00:00Z"
    );
    // Compare with an independent calendar through a complete Gregorian cycle.
    for day in (0..146097).chain([2932896]) {
        let seconds = day * 86400 + 17 * 3600 + 37 * 60 + 23;
        let date = time::OffsetDateTime::from_unix_timestamp(seconds as i64).unwrap();
        let expected = date
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        assert_eq!(
            rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds)),
            expected
        );
        assert_eq!(seconds_from_rfc3339(&expected), Some(seconds));
    }
}

#[test]
fn malformed_clock() {
    for s in [
        "",
        "1969-12-31T23:59:59Z",
        "0000-01-01T00:00:00Z",
        "10000-01-01T00:00:00Z",
        "2027-00-01T00:00:00Z",
        "2027-13-01T00:00:00Z",
        "2027-01-00T00:00:00Z",
        "2027-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2024-02-30T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2027-01-32T00:00:00Z",
        "2027-01-99T00:00:00Z",
        "2027-01-01T24:00:00Z",
        "2027-01-01T00:60:00Z",
        "2027-01-01T00:00:60Z",
        "2027-01-01T00:00:00.0Z",
        "2027-01-01T00:00:00+00:00",
        "2027-01-01T00:00:00ZZ",
        "é27-01-01T00:00:00Z",
        "2027-01-01T00:00:00",
    ] {
        assert_eq!(seconds_from_rfc3339(s), None, "{s}");
    }
    for i in 0..20 {
        let mut s = "2027-11-11T11:11:11Z".to_owned();
        s.replace_range(i..=i, "x");
        assert_eq!(seconds_from_rfc3339(&s), None, "{s}");
    }
}

#[test]
fn page_then_cursor_then_search() {
    assert_eq!((DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE), (50, 200));
    assert_eq!(
        PageRequest::default(),
        PageRequest {
            limit: 50,
            cursor: None
        }
    );
    strict(&PageRequest::default(), r#"{"limit":50,"cursor":null}"#);
    let limit_err = CoreError::InvalidRequest("page limit must be between 1 and 200".into());
    let cursor_err = CoreError::InvalidRequest("page cursor must not be empty".into());
    let text_err =
        CoreError::InvalidRequest("directory text must contain between 1 and 128 bytes".into());
    for (limit, cursor, expected) in [
        (0, Some(""), Err(limit_err.clone())),
        (201, None, Err(limit_err.clone())),
        (u32::MAX, Some(""), Err(limit_err)),
        (1, None, Ok(())),
        (2, Some(""), Err(cursor_err)),
        (199, Some(" "), Ok(())),
        (200, Some("opaque"), Ok(())),
    ] {
        let page = PageRequest {
            limit,
            cursor: cursor.map(str::to_owned),
        };
        assert_eq!(
            PageRequest::new(limit, page.cursor.clone()),
            expected.clone().map(|()| page.clone())
        );
        for (text, valid) in [
            (None, true),
            (Some(""), false),
            (Some(" \u{2002}"), false),
            (Some("a"), true),
            (Some(" x "), true),
            (Some("é"), true),
            (Some("x".repeat(127).as_str()), true),
            (Some("é".repeat(64).as_str()), true),
            (Some(format!("{}a", "é".repeat(64)).as_str()), false),
        ] {
            let query = DirectoryQuery {
                page: page.clone(),
                text: text.map(str::to_owned),
            };
            assert_eq!(
                query.validate(),
                expected
                    .clone()
                    .and(if valid { Ok(()) } else { Err(text_err.clone()) })
            );
        }
    }
    let long = "x".repeat(4096);
    assert_eq!(
        PageRequest::new(200, Some(long.clone())).unwrap().cursor,
        Some(long)
    );
    strict(
        &Page::new(Vec::<u32>::new(), None),
        r#"{"items":[],"next_cursor":null}"#,
    );
    strict(
        &Page::new(vec![3, 1, 3], Some("".into())),
        r#"{"items":[3,1,3],"next_cursor":""}"#,
    );
    let large = Page::new(vec![0; 201], Some("a".into()));
    assert_eq!(
        (large.items.len(), large.next_cursor),
        (201, Some("a".into()))
    );
    rejects::<Page<u32>>(&[r#"{"items":[-1]}"#]);
    strict(
        &DirectoryQuery::default(),
        r#"{"limit":50,"cursor":null,"text":null}"#,
    );
    assert_eq!(DirectoryQuery::default().validate(), Ok(()));
    let invalid: DirectoryQuery =
        serde_json::from_str(r#"{"limit":0,"cursor":"","text":"x"}"#).unwrap();
    strict(&invalid, r#"{"limit":0,"cursor":"","text":"x"}"#);
    strict(&invalid.page, r#"{"limit":0,"cursor":""}"#);
    rejects::<PageRequest>(&[
        r#"{"limit":-1}"#,
        r#"{"limit":1,"limit":2}"#,
        r#"{"limit":4294967296}"#,
    ]);
    rejects::<DirectoryQuery>(&[r#"{"limit":1,"text":0}"#, r#"{"page":{"limit":1}}"#]);
}

#[test]
fn directory_records() {
    let minimal: PublicIdentity = serde_json::from_str(r#"{"subject":"s"}"#).unwrap();
    strict(
        &minimal,
        r#"{"subject":"s","display_name":null,"avatar_url":null}"#,
    );
    let identity = PublicIdentity {
        subject: SubjectId::new("b"),
        display_name: Some("B".into()),
        avatar_url: Some("a".into()),
    };
    strict(
        &identity,
        r#"{"subject":"b","display_name":"B","avatar_url":"a"}"#,
    );
    let user = RegisteredUser {
        identity,
        first_seen_at: "new".into(),
        last_seen_at: "old".into(),
    };
    strict(
        &user,
        r#"{"identity":{"subject":"b","display_name":"B","avatar_url":"a"},"first_seen_at":"new","last_seen_at":"old"}"#,
    );
    rejects::<RegisteredUser>(&[r#"{"identity":{"subject":"b"},"last_seen_at":false}"#]);
}

#[test]
fn capabilities_are_ordered_and_independent() {
    use Capability::*;
    let all = [
        (CreateSandbox, "create_sandbox"),
        (UseOwnSandboxes, "use_own_sandboxes"),
        (DeleteOwnSandbox, "delete_own_sandbox"),
        (ManageOwnProfiles, "manage_own_profiles"),
        (ManageOwnBots, "manage_own_bots"),
        (PublishTriggers, "publish_triggers"),
        (LaunchTriggers, "launch_triggers"),
        (ReadAllSandboxes, "read_all_sandboxes"),
        (ControlAnySandbox, "control_any_sandbox"),
        (ReadRuntimeInventory, "read_runtime_inventory"),
        (ReadEventLog, "read_event_log"),
        (ReadActivityLog, "read_activity_log"),
        (ReadUserDirectory, "read_user_directory"),
        (ConfigurePlatform, "configure_platform"),
        (ManageGatewayRecords, "manage_gateway_records"),
        (ManageProviderBindings, "manage_provider_bindings"),
        (UseBindingConversations, "use_binding_conversations"),
    ];
    labels(&all);
    let caps = all.map(|(cap, _)| cap);
    assert!(caps
        .windows(2)
        .all(|w| w[0] < w[1] && w[0].cmp(&w[1]).is_lt()));
    let full = Authorization::new(caps.into_iter().rev().chain(caps));
    assert_eq!(full.iter().collect::<Vec<_>>(), caps);
    wire(
        &full,
        &format!("[\"{}\"]", all.map(|(_, s)| s).join("\",\"")),
    );
    wire(&Authorization::none(), "[]");
    assert_eq!(Authorization::none(), Authorization::default());
    assert_eq!(Authorization::none(), Authorization::new([]));
    for cap in caps {
        assert_eq!(
            Authorization::none().require(cap),
            Err(CoreError::Forbidden)
        );
        assert_eq!(full.require(cap), Ok(()));
        let auth = Authorization::new([cap, cap]);
        let caller = Caller::new(SubjectId::new("s"), auth.clone());
        assert_eq!(caller.clone(), caller);
        assert_eq!(caller.subject.as_str(), "s");
        assert_eq!(caller.authorization, auth);
        for other in caps {
            let expected = if cap == other {
                Ok(())
            } else {
                Err(CoreError::Forbidden)
            };
            assert_eq!(auth.allows(other), cap == other);
            assert_eq!(auth.require(other), expected);
            assert_eq!(caller.require(other), expected);
            assert_eq!(hash(cap) == hash(other), cap == other);
        }
    }
    let one = Authorization::new([UseOwnSandboxes]);
    wire(&one, r#"["use_own_sandboxes"]"#);
    assert_eq!(
        serde_json::from_str::<Authorization>(r#"["use_own_sandboxes","use_own_sandboxes"]"#)
            .unwrap(),
        one
    );
    rejects::<Authorization>(&[
        "{}",
        r#"["delete_own_account"]"#,
        r#"["use_own_sandboxes","delete_own_account"]"#,
    ]);
}

#[test]
fn capacity_and_core_errors() {
    use CapacityKind::*;
    use CoreError::*;
    for (kind, code, msg, help) in [
        (
            Registrations,
            "registration_closed",
            "registration capacity is unavailable",
            "New sign-ups are temporarily closed. Existing accounts are unaffected.",
        ),
        (
            RetainedHomes,
            "sandbox_capacity_unavailable",
            "retained home capacity is unavailable",
            "Sandbox capacity is temporarily unavailable. Retry later.",
        ),
        (
            ActiveSessions,
            "session_capacity_unavailable",
            "active session capacity is unavailable",
            "Active session capacity is temporarily unavailable. Retry later.",
        ),
    ] {
        error(kind, msg);
        assert_eq!(kind.code(), code);
        assert_eq!(kind.guidance(), help);
        let wrapped = AdmissionCapacity(kind);
        assert_eq!(wrapped.code(), code);
        error(
            wrapped,
            &format!("admission capacity is unavailable: {msg}"),
        );
    }
    for (err, code, message) in [
        (
            AdmissionCeilingsWritesUnavailable,
            "admission_ceilings_writes_unavailable",
            "saving admission ceilings is not available yet",
        ),
        (
            AdmissionPaused,
            "admission_paused",
            "new work is temporarily paused; existing work continues",
        ),
        (
            AdmissionControlWritesUnavailable,
            "admission_control_writes_unavailable",
            "saving admission control is not available yet",
        ),
        (
            ModelBudgetWritesUnavailable,
            "model_budget_writes_unavailable",
            "saving model budget settings is not available yet",
        ),
        (Forbidden, "forbidden", "forbidden"),
        (
            InvalidRequest("x".into()),
            "invalid_request",
            "invalid request: x",
        ),
        (
            InvalidState("x".into()),
            "invalid_state",
            "invalid state for operation: x",
        ),
        (
            RuntimeUnavailable("x".into()),
            "runtime_unavailable",
            "runtime unavailable: x",
        ),
        (
            RuntimeRefused("x".into()),
            "runtime_refused",
            "runtime refused: x",
        ),
        (
            ServiceNotGranted("x".into()),
            "service_not_granted",
            "service not granted: x",
        ),
        (
            ServiceCatalogUnavailable("x".into()),
            "service_catalogue_unavailable",
            "service catalogue unavailable: x",
        ),
        (
            SkillCatalogUnavailable("x".into()),
            "skill_catalogue_unavailable",
            "skill catalogue unavailable: x",
        ),
    ] {
        assert_eq!(err.code(), code);
        error(err, message);
    }
}

#[test]
fn public_paths_name_the_same_items() {
    use cma_types::{
        activity, activity_detail, authz, clock, directory, error, ids, operation, operation_keys,
        paging, pressure, pressure_service,
    };
    macro_rules! aliases {
        ($module:ident, $($name:ident),+) => {$(
            assert_eq!(std::any::TypeId::of::<$module::$name>(),std::any::TypeId::of::<cma_types::$name>());
        )+};
    }
    aliases!(
        activity,
        ActivityAction,
        ActivityChannel,
        ActivityId,
        ActivityOutcome,
        ActivityQuery,
        ActivityResult,
        ActivitySummary,
        ActivityTarget
    );
    aliases!(activity_detail, ActivityDetail, DetailKey);
    aliases!(authz, Authorization, Caller, Capability);
    aliases!(directory, DirectoryQuery, PublicIdentity, RegisteredUser);
    aliases!(error, CoreError);
    aliases!(
        ids,
        AgentId,
        AgentProfileId,
        LaunchId,
        SandboxId,
        SandboxProfileId,
        ServiceHandoffId,
        ServiceId,
        SkillId,
        SubjectId,
        WorkspaceId,
        WorkspaceProfileId,
        WorktreeId
    );
    aliases!(operation, OperationClaim, OperationReservation, StoreError);
    aliases!(
        operation_keys,
        CompensationDebtKind,
        DerivedOpKey,
        DeterministicKeyTree,
        OutboxStatus
    );
    aliases!(paging, PageRequest);
    assert_eq!(
        std::any::TypeId::of::<paging::Page<()>>(),
        std::any::TypeId::of::<Page<()>>()
    );
    aliases!(
        pressure,
        CpuPressure,
        CpuPressurePolicy,
        CpuPressureSample,
        CpuPressureTransition,
        InvalidPressurePolicy,
        MemoryPressure,
        MemoryPressurePolicy,
        PressureSample,
        PressureTransition
    );
    aliases!(pressure_service, PressureEdges, PressureMonitor);
    assert_eq!(activity::DEFAULT_ACTIVITY_LIMIT, DEFAULT_ACTIVITY_LIMIT);
    assert_eq!(activity::MAX_ACTIVITY_LIMIT, MAX_ACTIVITY_LIMIT);
    assert_eq!(
        activity::ACTIVITY_OUTCOME_UNCONFIRMED,
        ACTIVITY_OUTCOME_UNCONFIRMED
    );
    assert_eq!(
        ids::DELETED_ACCOUNT_SUBJECT,
        cma_types::DELETED_ACCOUNT_SUBJECT
    );
    assert_eq!(paging::DEFAULT_PAGE_SIZE, DEFAULT_PAGE_SIZE);
    assert_eq!(paging::MAX_PAGE_SIZE, MAX_PAGE_SIZE);
    assert_eq!(operation_keys::SHARD_BUCKET_COUNT, SHARD_BUCKET_COUNT);
    assert_eq!(clock::rfc3339_at(UNIX_EPOCH), rfc3339_at(UNIX_EPOCH));
    assert_eq!(clock::seconds_from_rfc3339(""), seconds_from_rfc3339(""));
    assert_eq!(operation_keys::sandbox_shard_id("a"), sandbox_shard_id("a"));
    assert_eq!(operation_keys::pool_shard_id("a"), pool_shard_id("a"));
    assert_eq!(
        operation_keys::ingress_payload_digest(b"x"),
        ingress_payload_digest(b"x")
    );
}
