use crate::{rejects, wire};
use cma_types::*;

#[test]
fn detail_names_order_and_projection() {
    let keys = names!(DetailKey;
        Runtime => "runtime",
        Model => "model",
        ResourceName => "resource_name",
        Subject => "subject",
        ServiceId => "service_id",
        SkillId => "skill_id",
        Cursor => "cursor",
        Limit => "limit",
        Status => "status",
        Setting => "setting",
        CorrelationId => "correlation_id",
        AuthorizationGrantId => "authorization_grant_id",
        Revision => "revision",
        ProfileKind => "profile_kind",
        Visibility => "visibility",
        ActivityChannel => "activity_channel",
        RequestId => "request_id",
        RequestMethod => "request_method",
        RequestRoute => "request_route",
        CredentialKind => "credential_kind",
        ActorScope => "actor_scope",
        ScopeOwner => "scope_owner",
        HttpStatus => "http_status",
        DurationMs => "duration_ms",
        GatewayAuditWriter => "gateway_audit_writer",
    );
    crate::ordered(&keys);
    let mut detail = ActivityDetail::new();
    assert_eq!(detail, ActivityDetail::default());
    wire(&detail.request_summary(), "{}");
    assert!(keys
        .windows(2)
        .all(|w| w[0].0 < w[1].0 && w[0].0.cmp(&w[1].0).is_lt()));
    for (k, name) in keys.into_iter().rev() {
        assert_eq!(k.as_str(), name);
        assert_eq!(detail.get(k), None);
        for unknown in [format!("{k:?}"), name.to_uppercase(), format!(" {name} ")] {
            let ignored = ActivityDetail::from_stored([(unknown, "b".into())]);
            assert_eq!(ignored, ActivityDetail::new());
        }
        let mut padded = ActivityDetail::new();
        padded.record(k, " x ");
        assert_eq!(padded.get(k), Some(" x "));
        assert_eq!(
            ActivityDetail::from_stored([(name.into(), " x ".into())]),
            padded
        );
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
fn request_summary_preserves_values_without_normalizing_them() {
    let detail = ActivityDetail::from_stored([
        ("runtime".into(), " omitted ".into()),
        ("scope_owner".into(), " owner ".into()),
        ("activity_channel".into(), " web ".into()),
        ("request_id".into(), " 42 ".into()),
        ("request_method".into(), " POST ".into()),
        ("request_route".into(), " /é ".into()),
        ("credential_kind".into(), " ".into()),
        ("actor_scope".into(), "　scope　".into()),
        ("http_status".into(), " 200 ".into()),
        ("duration_ms".into(), " 0 ".into()),
    ]);
    let summary = detail.request_summary();
    wire(
        &summary,
        r#"{"activity_channel":" web ","request_id":" 42 ","request_method":" POST ","request_route":" /é ","credential_kind":" ","actor_scope":"　scope　","http_status":" 200 ","duration_ms":" 0 "}"#,
    );
    assert_eq!(summary.request_summary(), summary);
    assert_eq!(detail.get(DetailKey::Runtime), Some(" omitted "));
    assert_eq!(detail.get(DetailKey::ScopeOwner), Some(" owner "));
    assert_eq!(summary.get(DetailKey::ScopeOwner), None);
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
            assert_eq!(*e.metadata().level(), tracing::Level::WARN);
            assert_eq!(e.metadata().target(), "cma_types::activity_detail");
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
