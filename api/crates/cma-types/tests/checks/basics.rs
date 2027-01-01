use crate::{hash, labels, rejects, strict, uuid4, wire};
use cma_types::{ids::*, *};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn opaque_identifiers() {
    use serde::de::value::{Error, StrDeserializer};
    use serde::Deserialize;

    macro_rules! check {
        ($id:ident) => {{
            let strings = ["", "a", "A", "ABC", " AbC ", "b", "é"];
            for x in strings {
                let id = $id(x.into());
                assert_eq!(
                    $id::deserialize(StrDeserializer::<Error>::new(x)).unwrap(),
                    id
                );
                assert_eq!(id.as_str(), x);
                assert_eq!(id.to_string(), x);
                assert_eq!(format!("{id:>5.1}"), x);
                assert_eq!(format!("{id:>10}"), x);
                assert_eq!(hash(&id), hash(x));
                assert_eq!(format!("{id:?}"), format!("{}({x:?})", stringify!($id)));
                for y in strings {
                    let other = $id(y.into());
                    assert_eq!(id == other, x == y);
                    assert_eq!(id < other, x < y);
                    assert_eq!(id.cmp(&other), x.cmp(y));
                    assert_eq!(id.partial_cmp(&other), x.partial_cmp(y));
                }
            }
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
    for s in [" AbC ", "", "  ", "fake", "\0"] {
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
fn generated_identifier_text_preserves_both_parts() {
    assert_eq!(generated_identifier_text("cmd_", "7"), "cmd_7");
    assert_eq!(generated_identifier_text("", "é"), "é");
    assert_eq!(generated_identifier_text("agt_", ""), "agt_");
}

#[test]
fn owned_identifier_constructors_preserve_complete_text() {
    let subject = " owner ";
    let service = "service:α";
    let skill = "skill:native";
    assert_eq!(
        SubjectId::new(subject),
        SubjectId::from_text(subject.to_owned())
    );
    assert_eq!(
        ServiceId::new(service),
        ServiceId::from_text(service.to_owned())
    );
    assert_eq!(SkillId::new(skill), SkillId::from_text(skill.to_owned()));
    assert_eq!(SubjectId::from_text(subject.to_owned()).as_str(), subject);
    assert_eq!(ServiceId::from_text(service.to_owned()).as_str(), service);
    assert_eq!(SkillId::from_text(skill.to_owned()).as_str(), skill);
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
        "1970-01-01t00:00:00z",
        "1970-01-01t00:00:00Z",
        "1970-01-01T00:00:00z",
        " 1970-01-01T00:00:00Z ",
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
    let all = names!(Capability;
        CreateSandbox => "create_sandbox",
        UseOwnSandboxes => "use_own_sandboxes",
        DeleteOwnSandbox => "delete_own_sandbox",
        ManageOwnProfiles => "manage_own_profiles",
        ManageOwnBots => "manage_own_bots",
        PublishTriggers => "publish_triggers",
        LaunchTriggers => "launch_triggers",
        ReadAllSandboxes => "read_all_sandboxes",
        ControlAnySandbox => "control_any_sandbox",
        ReadRuntimeInventory => "read_runtime_inventory",
        ReadEventLog => "read_event_log",
        ReadActivityLog => "read_activity_log",
        ReadUserDirectory => "read_user_directory",
        ConfigurePlatform => "configure_platform",
        ManageGatewayRecords => "manage_gateway_records",
        ManageProviderBindings => "manage_provider_bindings",
        UseBindingConversations => "use_binding_conversations",
    );
    labels(&all);
    crate::ordered(&all);
    crate::discriminants(&all);
    rejects::<Capability>(&[r#""create""#]);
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
    for (i, &first) in caps.iter().enumerate() {
        for (j, &second) in caps.iter().enumerate().skip(i + 1) {
            let auth = Authorization::new([second, first]);
            assert_eq!(auth.iter().collect::<Vec<_>>(), [first, second]);
            let caller = Caller::new(SubjectId::new("s"), auth.clone());
            for (k, &requested) in caps.iter().enumerate() {
                let allowed = k == i || k == j;
                let result = if allowed {
                    Ok(())
                } else {
                    Err(CoreError::Forbidden)
                };
                assert_eq!(auth.allows(requested), allowed);
                assert_eq!(auth.require(requested), result);
                assert_eq!(caller.require(requested), result);
            }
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
fn canonical_content_digest() {
    let value = serde_json::json!({"b": 0, "a": [{"b": 2, "a": true}, 1]});
    assert_eq!(
        content_digest(&value).unwrap(),
        "a68947ae892bc50a6712f8baee6de5f1b206c763421dcb05587b92ebb06b80f3"
    );
}

#[test]
fn canonical_content_digest_retains_nested_positions_and_utf8_keys() {
    let value = serde_json::json!({
        "é": [null, true, {"y": "kept", "a": -3}],
        "z": {"n": 1.25, "a": [4, 2]},
        "aa": false,
        "a": {},
    });
    let expected = "b6c3a70f6af69d19e5c66f352053188b5002f1e1b514efd71004e67269f68de0";
    assert_eq!(content_digest(&value).unwrap(), expected);

    let mut reordered = value;
    reordered["z"]["a"] = serde_json::json!([2, 4]);
    assert_ne!(content_digest(&reordered).unwrap(), expected);
}

#[test]
fn authorization_accepts_long_iterators_and_preserves_exact_membership() {
    use Capability::{ConfigurePlatform, CreateSandbox, UseBindingConversations, UseOwnSandboxes};

    let input = (0..200).map(|n| match n % 3 {
        0 => UseBindingConversations,
        1 => UseOwnSandboxes,
        _ => CreateSandbox,
    });
    let authorizations = Authorization::new(input);
    assert_eq!(
        authorizations.iter().collect::<Vec<_>>(),
        [CreateSandbox, UseOwnSandboxes, UseBindingConversations]
    );
    assert_eq!(
        serde_json::to_string(&authorizations).unwrap(),
        r#"["create_sandbox","use_own_sandboxes","use_binding_conversations"]"#
    );
    assert!(authorizations.allows(UseBindingConversations));
    assert!(!authorizations.allows(ConfigurePlatform));
    assert_eq!(
        authorizations.require(ConfigurePlatform),
        Err(CoreError::Forbidden)
    );
}

#[test]
fn authorization_iter_preserves_the_order_and_exact_length() {
    use Capability::{ConfigurePlatform, CreateSandbox, UseBindingConversations};

    let authorization = Authorization::new([
        UseBindingConversations,
        ConfigurePlatform,
        CreateSandbox,
        ConfigurePlatform,
    ]);
    let mut grants = authorization.iter();
    assert_eq!(grants.size_hint(), (3, Some(3)));
    assert_eq!(grants.next(), Some(CreateSandbox));
    assert_eq!(grants.size_hint(), (2, Some(2)));
    assert_eq!(grants.nth(1), Some(UseBindingConversations));
    assert_eq!(grants.next(), None);
    assert_eq!(grants.size_hint(), (0, Some(0)));

    let empty = Authorization::none();
    assert_eq!(empty.iter().next(), None);
    assert_eq!(empty.iter().size_hint(), (0, Some(0)));
}
