use crate::{hash, labels, rejects, strict, uuid4, wire};
use cma_types::*;
use std::time::Duration;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

#[test]
fn activity_values() {
    let id = ActivityId::generate();
    uuid4(&id.0, "act_");
    assert_ne!(id, ActivityId::generate());
    assert_eq!(hash(&id), hash(&id.0));
    wire(&ActivityId("".into()), r#""""#);
    rejects::<ActivityId>(&["{}", "[]", "1"]);
    assert_eq!(ACTIVITY_OUTCOME_UNCONFIRMED, "outcome_unconfirmed");
    use ActivityAction::*;
    labels(&[
        (Authenticate, "authenticate"),
        (Create, "create"),
        (Read, "read"),
        (List, "list"),
        (Update, "update"),
        (Delete, "delete"),
        (Configure, "configure"),
        (GatewayRecordWrite, "gateway_record_write"),
        (GatewayRecordRead, "gateway_record_read"),
        (GatewayRecordDelete, "gateway_record_delete"),
    ]);
    use ActivityChannel::*;
    let channels = [
        (Web, "web"),
        (Api, "api"),
        (Cli, "cli"),
        (Sdk, "sdk"),
        (Service, "service"),
        (Unknown, "unknown"),
    ];
    labels(&channels);
    for (ch, s) in channels {
        assert_eq!(ch.as_str(), s);
    }
    use ActivityResult::*;
    let results = [
        (Succeeded, "succeeded"),
        (Refused, "refused"),
        (Failed, "failed"),
    ];
    labels(&results);
    for (result, s) in results {
        assert_eq!(result.as_str(), s);
    }
    for (target, name) in [
        (ActivityTarget::Subject(SubjectId::new("v")), "subject"),
        (ActivityTarget::Service(ServiceId::new("v")), "service"),
        (ActivityTarget::Skill(SkillId::new("v")), "skill"),
        (ActivityTarget::Resource("v".into()), "resource"),
    ] {
        wire(&target, &format!(r#"{{"kind":"{name}","id":"v"}}"#));
        assert_eq!(
            serde_json::from_str::<ActivityTarget>(&format!(
                r#"{{"id":"v","extra":1,"kind":"{name}"}}"#
            ))
            .unwrap(),
            target
        );
    }
    rejects::<ActivityTarget>(&[
        r#"{"kind":"subject"}"#,
        r#"{"kind":"other","id":"v"}"#,
        r#"{"kind":"skill","id":2}"#,
    ]);
    for (outcome, text) in [
        (ActivityOutcome::Succeeded, r#"{"status":"succeeded"}"#),
        (
            ActivityOutcome::Refused("".into()),
            r#"{"status":"refused","code":""}"#,
        ),
        (
            ActivityOutcome::Failed("x".into()),
            r#"{"status":"failed","code":"x"}"#,
        ),
    ] {
        wire(&outcome, text);
        assert_eq!(
            serde_json::from_str::<ActivityOutcome>(&text.replacen('{', r#"{"extra":0,"#, 1))
                .unwrap(),
            outcome
        );
    }
    rejects::<ActivityOutcome>(&[
        r#"{"status":"succeeded","code":"x"}"#,
        r#"{"status":"failed"}"#,
        r#"{"status":"refused","code":false}"#,
        r#"{"status":"unknown"}"#,
    ]);
}

#[test]
fn summary_and_filter_forms() {
    let minimal = r#"{"id":"a","at":"t","action":"delete","outcome":{"status":"succeeded"}}"#;
    let mut row: ActivitySummary = serde_json::from_str(minimal).unwrap();
    assert_eq!(row.detail, ActivityDetail::default());
    strict(
        &row,
        r#"{"id":"a","at":"t","actor":null,"action":"delete","target":null,"outcome":{"status":"succeeded"},"detail":{}}"#,
    );
    row.actor = Some(SubjectId::new("b"));
    row.target = Some(ActivityTarget::Resource("r".into()));
    row.detail.record(DetailKey::Limit, "1");
    let full = r#"{"id":"a","at":"t","actor":"b","action":"delete","target":{"kind":"resource","id":"r"},"outcome":{"status":"succeeded"},"detail":{"limit":"1"}}"#;
    strict(&row, full);
    row.recorded_at = Some("private".into());
    assert_eq!(serde_json::to_string(&row).unwrap(), full);
    rejects::<ActivitySummary>(&[
        &minimal.replacen('{', r#"{"recorded_at":"x","#, 1),
        &minimal.replace("\"a\"", "null"),
    ]);
    assert_eq!((DEFAULT_ACTIVITY_LIMIT, MAX_ACTIVITY_LIMIT), (50, 200));
    let q = ActivityQuery::default();
    strict(
        &q,
        r#"{"actor":null,"action":null,"result":null,"channel":null,"recorded_from":null,"recorded_before":null,"limit":50,"cursor":null}"#,
    );
    assert_eq!(
        serde_json::from_str::<ActivityQuery>(r#"{"limit":50}"#).unwrap(),
        q
    );
    let full = ActivityQuery {
        actor: Some(SubjectId::new("x")),
        action: Some(ActivityAction::Read),
        result: Some(ActivityResult::Failed),
        channel: Some(ActivityChannel::Web),
        recorded_from: Some("a".into()),
        recorded_before: Some("b".into()),
        exclude_successful_reads: true,
        requests_only: true,
        limit: 0,
        cursor: Some("c".into()),
    };
    strict(
        &full,
        r#"{"actor":"x","action":"read","result":"failed","channel":"web","recorded_from":"a","recorded_before":"b","exclude_successful_reads":true,"requests_only":true,"limit":0,"cursor":"c"}"#,
    );
    rejects::<ActivityQuery>(&[r#"{"limit":-1}"#, r#"{"limit":2,"requests_only":null}"#]);
}

fn invalid(msg: &str) -> CoreError {
    CoreError::InvalidRequest(msg.into())
}

#[test]
fn actor_limit_cursor_time_precedence() {
    let actor_err = invalid("request history requires one exact actor");
    let limit_err = invalid("activity limit must be between 1 and 200");
    let cursor_err = invalid("activity cursor is invalid");
    let time_err = invalid("activity time must be RFC 3339");
    let mut q = ActivityQuery {
        requests_only: true,
        limit: 0,
        cursor: Some("".into()),
        recorded_from: Some("".into()),
        ..Default::default()
    };
    assert_eq!(q.validate(), Err(actor_err.clone()));
    q.actor = Some(SubjectId::new("x"));
    assert_eq!(q.validate(), Err(limit_err.clone()));
    q.limit = 1;
    assert_eq!(q.validate(), Err(cursor_err.clone()));
    q.cursor = None;
    assert_eq!(q.validate(), Err(time_err));
    q.recorded_from = None;
    for actor in [
        "",
        " ",
        " a",
        "a\u{2003}",
        "a\0b",
        "a\u{80}b",
        &"a".repeat(257),
    ] {
        q.actor = Some(SubjectId::new(actor));
        assert_eq!(q.validate(), Err(actor_err.clone()));
        q.requests_only = false;
        assert_eq!(q.validate(), Ok(()));
        q.requests_only = true;
    }
    for actor in ["a", "a b", &"x".repeat(255), &"é".repeat(128)] {
        q.actor = Some(SubjectId::new(actor));
        assert_eq!(q.validate(), Ok(()));
    }
    for limit in [0, 1, 2, 199, 200, 201, u32::MAX] {
        q.limit = limit;
        assert_eq!(
            q.validate(),
            if (1..=200).contains(&limit) {
                Ok(())
            } else {
                Err(limit_err.clone())
            }
        );
    }
    q.limit = 50;
    for cursor in [
        "",
        "1",
        ":x",
        "1:",
        "x:y",
        " 1:z",
        "-9223372036854775809:x",
        "9223372036854775808:x",
        &format!("1:{}a", "é".repeat(127)),
    ] {
        q.cursor = Some(cursor.into());
        assert_eq!(q.validate(), Err(cursor_err.clone()), "{cursor}");
    }
    for cursor in [
        "0:a",
        "-1::",
        "+1: ",
        "001:a:b",
        "-9223372036854775808:x",
        "9223372036854775807:z",
        &format!("1:{}", "é".repeat(127)),
        &format!("1:{}", "a".repeat(253)),
    ] {
        q.cursor = Some(cursor.into());
        assert_eq!(q.validate(), Ok(()));
    }
}

fn bounds(from: Option<&str>, before: Option<&str>) -> ActivityQuery {
    ActivityQuery {
        recorded_from: from.map(str::to_owned),
        recorded_before: before.map(str::to_owned),
        ..Default::default()
    }
}

#[test]
fn fractional_bounds() {
    assert_eq!(bounds(None, None).recorded_bounds_ms(), Ok((None, None)));
    for (stamp, ms) in [
        ("0000-01-01T00:00:00Z", -62167219200000),
        ("1969-12-31T23:59:59.998999999Z", -1),
        ("1969-12-31T23:59:59.999Z", -1),
        ("1969-12-31T23:59:59.99900000001Z", 0),
        ("1969-12-31t23:59:59.999999999z", 0),
        ("1970-01-01T00:00:00Z", 0),
        ("1970-01-01T08:00:00.000000000000+08:00", 0),
        ("1970-01-01T00:00:00.00000000001Z", 1),
        ("1970-01-01T00:00:00.000001Z", 1),
        ("1970-01-01T00:00:00.000999999Z", 1),
        ("1970-01-01T00:00:00.001Z", 1),
        ("1970-01-01T00:00:00.001000001Z", 2),
        ("9999-12-31T23:59:59.999999999Z", 253402300800000),
    ] {
        assert_eq!(
            bounds(Some(stamp), None).recorded_bounds_ms(),
            Ok((Some(ms), None)),
            "{stamp}"
        );
        assert_eq!(
            bounds(None, Some(stamp)).recorded_bounds_ms(),
            Ok((None, Some(ms)))
        );
    }
    for (a, b) in [
        ("1970-01-01T00:00:00.000001Z", "1970-01-01T00:00:00.000002Z"),
        (
            "1970-01-01T00:00:00.00000000020Z",
            "1970-01-01T02:00:00.000000000201+02:00",
        ),
        (
            "1970-01-01T00:00:00.00000000012z",
            "1969-12-31T23:00:00.0000000002-01:00",
        ),
    ] {
        assert_eq!(
            bounds(Some(a), Some(b)).recorded_bounds_ms(),
            Ok((Some(1), Some(1)))
        );
        for rejected in [bounds(Some(a), Some(a)), bounds(Some(b), Some(a))] {
            let err = invalid("activity start must precede its end");
            assert_eq!(rejected.validate(), Err(err.clone()));
            assert_eq!(rejected.recorded_bounds_ms(), Err(err));
        }
    }
    let same = bounds(
        Some("1970-01-01T00:00:00.00000000010Z"),
        Some("1970-01-01T01:00:00.0000000001+01:00"),
    );
    assert_eq!(
        same.validate(),
        Err(invalid("activity start must precede its end"))
    );
    for s in [
        "",
        "1970-02-29T00:00:00Z",
        "2026-01-01",
        "invalid",
        "1970-01-01T00:00:00Z ",
    ] {
        for q in [
            bounds(None, Some(s)),
            bounds(Some(s), None),
            bounds(Some(s), Some(s)),
        ] {
            assert_eq!(
                q.recorded_bounds_ms(),
                Err(invalid("activity time must be RFC 3339"))
            );
        }
    }
}

#[test]
fn retention_and_mapping() {
    let now = OffsetDateTime::parse("1970-01-02T03:00:00.0005+03:00", &Rfc3339).unwrap();
    let day = Duration::from_secs(86400);
    let ns = Duration::from_nanos(1);
    let q = ActivityQuery::default();
    for d in [
        Duration::ZERO,
        day - ns,
        day + ns,
        day + Duration::from_secs(1),
        day * u32::MAX,
        day * u32::MAX + day,
        Duration::MAX,
    ] {
        assert!(ActivityRetention::for_query(d, now, &q).is_none());
    }
    let at_year_zero = OffsetDateTime::parse("0000-01-02T00:00:00Z", &Rfc3339).unwrap();
    assert_eq!(
        ActivityRetention::for_query(day, at_year_zero, &q)
            .unwrap()
            .policy_retained_from,
        "0000-01-01T00:00:00Z"
    );
    assert!(ActivityRetention::for_query(day * 2, at_year_zero, &q).is_none());
    assert!(ActivityRetention::for_query(day, now, &bounds(Some("bad"), None)).is_none());
    let mut calls = 0;
    let empty = ActivityPage::new(Page::new(Vec::<u8>::new(), None), None).map(|_| calls += 1);
    assert!(empty.items.is_empty() && empty.retention.is_none() && empty.next_cursor.is_none());
    assert_eq!(calls, 0);
    for (stamp, from, before) in [
        ("1969-12-31T23:59:59.999Z", true, true),
        ("1970-01-01T00:00:00Z", true, true),
        ("1970-01-01T00:00:00.000001Z", false, true),
        ("1970-01-01T00:00:00.001Z", false, true),
        ("1970-01-01T00:00:00.001001Z", false, false),
    ] {
        for (query, expected) in [
            (bounds(Some(stamp), None), from),
            (bounds(None, Some(stamp)), before),
        ] {
            let r = ActivityRetention::for_query(day, now, &query).unwrap();
            assert_eq!(r.days, 1);
            assert_eq!(r.policy_retained_from, "1970-01-01T03:00:00.0005+03:00");
            assert_eq!(r.includes_older_history, expected);
        }
    }
    let r = ActivityRetention::for_query(day * 2, now, &q).unwrap();
    let page = ActivityPage::new(Page::new(vec![3, 1, 3], Some("cursor".into())), Some(r));
    assert_eq!(page.items, [3, 1, 3]);
    let result = page.map(|x| {
        calls += 1;
        format!("{calls}-{x}")
    });
    assert_eq!(result.items, ["1-3", "2-1", "3-3"]);
    assert_eq!(result.next_cursor.as_deref(), Some("cursor"));
    let retained = result.retention.unwrap();
    assert_eq!(retained.days, 2);
    assert_eq!(
        retained.policy_retained_from,
        "1969-12-31T03:00:00.0005+03:00"
    );
    assert!(!retained.includes_older_history);
}

#[test]
fn detail_names_order_and_projection() {
    use DetailKey::*;
    let keys = [
        (Runtime, "runtime"),
        (Model, "model"),
        (ResourceName, "resource_name"),
        (Subject, "subject"),
        (ServiceId, "service_id"),
        (SkillId, "skill_id"),
        (Cursor, "cursor"),
        (Limit, "limit"),
        (Status, "status"),
        (Setting, "setting"),
        (CorrelationId, "correlation_id"),
        (AuthorizationGrantId, "authorization_grant_id"),
        (Revision, "revision"),
        (ProfileKind, "profile_kind"),
        (Visibility, "visibility"),
        (ActivityChannel, "activity_channel"),
        (RequestId, "request_id"),
        (RequestMethod, "request_method"),
        (RequestRoute, "request_route"),
        (CredentialKind, "credential_kind"),
        (ActorScope, "actor_scope"),
        (ScopeOwner, "scope_owner"),
        (HttpStatus, "http_status"),
        (DurationMs, "duration_ms"),
        (GatewayAuditWriter, "gateway_audit_writer"),
    ];
    let mut detail = ActivityDetail::new();
    assert_eq!(detail, ActivityDetail::default());
    wire(&detail.request_summary(), "{}");
    assert!(keys
        .windows(2)
        .all(|w| w[0].0 < w[1].0 && w[0].0.cmp(&w[1].0).is_lt()));
    for (k, name) in keys.into_iter().rev() {
        assert_eq!(k.as_str(), name);
        assert_eq!(detail.get(k), None);
        detail.record(k, name);
    }
    let expected = keys.map(|(_, n)| format!(r#""{n}":"{n}""#)).join(",");
    wire(&detail, &format!("{{{expected}}}"));
    let summary = detail.request_summary();
    wire(
        &summary,
        r#"{"activity_channel":"activity_channel","request_id":"request_id","request_method":"request_method","request_route":"request_route","credential_kind":"credential_kind","actor_scope":"actor_scope","http_status":"http_status","duration_ms":"duration_ms"}"#,
    );
    for (k, name) in keys {
        assert_eq!(detail.get(k), Some(name));
    }
}

#[test]
fn stored_detail_limits() {
    let mut d = ActivityDetail::from_stored([
        ("runtime".into(), "a".into()),
        ("Runtime".into(), "b".into()),
        ("runtime".into(), "".into()),
    ]);
    wire(&d, r#"{"runtime":""}"#);
    assert_eq!(
        serde_json::from_str::<ActivityDetail>(r#"{"runtime":"old","runtime":"","extra":"drop"}"#)
            .unwrap(),
        d
    );
    rejects::<ActivityDetail>(&[r#"{"runtime":0}"#, r#"{"extra":null}"#, "[]"]);
    for n in [0, 509, 510, 511, 512, 513, 1000] {
        for tail in ["", "x", "é", "🦀"] {
            let s = format!("{}{tail}", "x".repeat(n));
            let expected = if s.len() <= 512 {
                s.clone()
            } else {
                "x".repeat(n.min(512))
            };
            d.record(DetailKey::Runtime, &s);
            assert_eq!(d.get(DetailKey::Runtime), Some(expected.as_str()));
            let loaded = ActivityDetail::from_stored([("runtime".into(), s)]);
            assert_eq!(loaded, d);
        }
    }
    d.record(DetailKey::ResourceName, "é".repeat(400));
    assert_eq!(
        d.get(DetailKey::ResourceName),
        Some("é".repeat(256).as_str())
    );
}

#[test]
fn unknown_detail_key_warning() {
    use std::sync::{Arc, Mutex};
    use tracing::{
        span::{Attributes, Id, Record},
        Event, Metadata, Subscriber,
    };
    #[derive(Default, Clone)]
    struct Warnings(Arc<Mutex<Vec<(String, String)>>>);
    impl Subscriber for Warnings {
        fn enabled(&self, meta: &Metadata<'_>) -> bool {
            *meta.level() == tracing::Level::WARN
        }
        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }
        fn record(&self, _: &Id, _: &Record<'_>) {}
        fn record_follows_from(&self, _: &Id, _: &Id) {}
        fn enter(&self, _: &Id) {}
        fn exit(&self, _: &Id) {}
        fn event(&self, e: &Event<'_>) {
            e.record(
                &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                    self.0
                        .lock()
                        .unwrap()
                        .push((field.name().into(), format!("{value:?}")));
                },
            );
        }
    }
    let warnings = Warnings::default();
    tracing::subscriber::with_default(warnings.clone(), || {
        let loaded = ActivityDetail::from_stored([
            ("extra".into(), "omitted".into()),
            ("limit".into(), "2".into()),
        ]);
        wire(&loaded, r#"{"limit":"2"}"#);
    });
    let mut fields = warnings.0.lock().unwrap();
    fields.sort();
    assert_eq!(
        *fields,
        vec![
            ("key".into(), "extra".into()),
            (
                "message".into(),
                "dropped an unrecognized activity-detail key".into()
            )
        ]
    );
}
