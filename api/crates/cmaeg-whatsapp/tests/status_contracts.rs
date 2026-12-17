use cmaeg_core::channel::{AdmissionPolicy, Source};
use cmaeg_whatsapp::whatsapp::{
    status::{extract, Kind},
    webhook::Error,
};
use serde_json::{json, Value};

fn source() -> Source {
    Source::Whatsapp {
        app_id: "12345".into(),
        waba_id: "23456".into(),
        phone_number_id: "34567".into(),
        group_ids: vec![],
        message_events: false,
        forms_enabled: false,
        admission: AdmissionPolicy::All {},
    }
}

fn status(kind: &str) -> Value {
    json!({"id":"wamid.reply", "status":kind, "timestamp":"1800000000", "recipient_id":"447700900123"})
}

fn envelope(statuses: Vec<Value>) -> Value {
    json!({"object":"whatsapp_business_account", "entry":[{"id":"23456", "changes":[{
        "field":"messages", "value":{"messaging_product":"whatsapp", "metadata":{"phone_number_id":"34567"}, "statuses":statuses}
    }]}]})
}

fn parse(body: &Value) -> Result<Vec<cmaeg_whatsapp::whatsapp::status::Status>, Error> {
    extract(&source(), &serde_json::to_vec(body).unwrap())
}

#[test]
fn raw_entries_count_before_deduplication_and_unknown_status_filtering() {
    for kind in ["read", "future_status"] {
        assert_eq!(
            parse(&envelope(vec![status(kind); 100])).unwrap().len(),
            usize::from(kind == "read")
        );
        assert_eq!(
            parse(&envelope(vec![status(kind); 101])),
            Err(Error::TooMany)
        );
    }
    let mut items = vec![json!({"status":"future_status"}); 100];
    assert!(parse(&envelope(items.clone())).unwrap().is_empty());
    items.push(status("read"));
    assert_eq!(parse(&envelope(items)), Err(Error::TooMany));
    let mut body = envelope(vec![status("read"); 60]);
    let duplicate = body["entry"][0]["changes"][0].clone();
    body["entry"][0]["changes"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert_eq!(parse(&body), Err(Error::TooMany));
}

#[test]
fn kinds_group_participants_and_timestamps_remain_distinct() {
    for (name, kind) in [
        ("sent", Kind::Sent),
        ("delivered", Kind::Delivered),
        ("read", Kind::Read),
        ("played", Kind::Played),
        ("failed", Kind::Failed),
    ] {
        let result = parse(&envelope(vec![status(name)])).unwrap();
        assert_eq!(result[0].kind, kind);
        assert_eq!(kind.as_str(), name);
        assert_eq!(result[0].message_id, "wamid.reply");
        assert_eq!(result[0].recipient, "447700900123");
        assert_eq!(result[0].timestamp, 1800000000);
        assert_eq!(result[0].participant, None);
        assert!(!result[0].group);
    }
    let mut group = status("read");
    group["recipient_type"] = "group".into();
    group["recipient_id"] = "1234567890123456".into();
    group["recipient_participant_id"] = "447700900999".into();
    let mut other = group.clone();
    other["recipient_participant_id"] = "447700900888".into();
    let mut later = group.clone();
    later["timestamp"] = "1800000001".into();
    let result = parse(&envelope(vec![
        status("read"),
        group.clone(),
        group,
        other,
        later,
    ]))
    .unwrap();
    assert_eq!(result.len(), 4);
    assert!(result[1].group);
    assert_eq!(result[1].recipient, "1234567890123456");
    assert_eq!(result[1].participant.as_deref(), Some("447700900999"));
}

#[test]
fn source_filtering_precedes_counting_and_provider_errors_are_not_retained() {
    for (pointer, wrong) in [
        ("/entry/0/id", "99999"),
        ("/entry/0/changes/0/field", "other"),
        ("/entry/0/changes/0/value/messaging_product", "other"),
        ("/entry/0/changes/0/value/metadata/phone_number_id", "99999"),
    ] {
        let mut body = envelope(vec![status("read"); 101]);
        *body.pointer_mut(pointer).unwrap() = wrong.into();
        assert!(parse(&body).unwrap().is_empty(), "{pointer}");
    }
    let failed = status("failed");
    let mut with_error = failed.clone();
    with_error["errors"] =
        json!([{"message":"provider detail", "href":"https://untrusted.invalid"}]);
    assert_eq!(
        parse(&envelope(vec![failed])),
        parse(&envelope(vec![with_error]))
    );
}

#[test]
fn malformed_envelopes_and_recipient_shapes_are_refused() {
    assert_eq!(extract(&source(), b"{"), Err(Error::Envelope));
    assert_eq!(parse(&json!({})), Err(Error::Envelope));
    for (field, bad) in [
        ("id", json!("../message")),
        ("recipient_id", json!("not-numeric")),
        ("timestamp", json!(0)),
        ("timestamp", json!("-1")),
        ("recipient_type", json!("broadcast")),
        ("recipient_type", Value::Null),
        ("recipient_participant_id", json!("447700900999")),
        ("status", Value::Null),
    ] {
        let mut raw = status("read");
        raw[field] = bad;
        assert_eq!(parse(&envelope(vec![raw])), Err(Error::Message), "{field}");
    }
    let mut body = envelope(vec![]);
    body["entry"][0]["changes"][0]["value"]["statuses"] = json!({});
    assert_eq!(parse(&body), Err(Error::Envelope));
}
