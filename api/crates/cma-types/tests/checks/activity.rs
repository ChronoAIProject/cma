use crate::{hash, labels, rejects, strict, uuid4, wire};
use cma_types::*;
use std::time::Duration;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

#[test]
fn activity_values() {
    use serde::de::value::{Error, StrDeserializer};
    use serde::Deserialize;
    for s in ["A", "a", " AbC "] {
        let id = ActivityId(s.into());
        assert_eq!(
            ActivityId::deserialize(StrDeserializer::<Error>::new(s)).unwrap(),
            id
        );
        assert_eq!(id == ActivityId("a".into()), s == "a");
        assert_eq!(format!("{id:?}"), format!("ActivityId({s:?})"));
        assert_eq!(hash(&id), hash(s));
    }
    rejects::<ActivityAction>(&[r#""login""#]);
    let id = ActivityId::generate();
    uuid4(&id.0, "act_");
    assert_eq!(activity::activity_id_text("a1"), "act_a1");
    assert_eq!(activity::activity_id_text(""), "act_");
    assert_ne!(id, ActivityId::generate());
    assert_eq!(hash(&id), hash(&id.0));
    wire(&ActivityId("".into()), r#""""#);
    rejects::<ActivityId>(&["{}", "[]", "1"]);
    assert_eq!(ACTIVITY_OUTCOME_UNCONFIRMED, "outcome_unconfirmed");
    labels(&names!(ActivityAction;
        Authenticate => "authenticate",
        Create => "create",
        Read => "read",
        List => "list",
        Update => "update",
        Delete => "delete",
        Configure => "configure",
        GatewayRecordWrite => "gateway_record_write",
        GatewayRecordRead => "gateway_record_read",
        GatewayRecordDelete => "gateway_record_delete",
    ));
    let channels = names!(ActivityChannel;
        Web => "web",
        Api => "api",
        Cli => "cli",
        Sdk => "sdk",
        Service => "service",
        Unknown => "unknown",
    );
    labels(&channels);
    for (ch, s) in channels {
        assert_eq!(ch.as_str(), s);
    }
    let results = names!(ActivityResult;
        Succeeded => "succeeded",
        Refused => "refused",
        Failed => "failed",
    );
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
    assert_eq!(row.recorded_at, None);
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
    rejects::<ActivityQuery>(&[r#"{"size":50}"#, r#"{"limit":1,"hide_reads":true}"#]);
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
    let both = ActivityQuery {
        exclude_successful_reads: true,
        requests_only: true,
        ..Default::default()
    };
    assert_eq!(both.validate(), Err(actor_err.clone()));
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
fn retention_uses_time_bounds_and_mapping_preserves_order() {
    let page = Page::new(vec![3, 1, 2], None);
    assert_eq!(page.items, [3, 1, 2]);
    let activity = ActivityPage::new(page, None);
    assert_eq!(activity.items, [3, 1, 2]);
    assert_eq!(activity.map(|x| x + 1).items, [4, 2, 3]);
    let query = ActivityQuery {
        limit: 0,
        ..Default::default()
    };
    let retained = ActivityRetention::for_query(
        Duration::from_secs(3 * 86400),
        OffsetDateTime::UNIX_EPOCH,
        &query,
    )
    .unwrap();
    assert_eq!(retained.days, 3);
    assert_eq!(retained.policy_retained_from, "1969-12-29T00:00:00Z");
    assert!(!retained.includes_older_history);
}
