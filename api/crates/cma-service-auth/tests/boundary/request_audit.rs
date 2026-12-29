use cma_service_auth::request_audit::{Client, Credential, Event, Identity, Scope};
use serde_json::{json, Value};

const RESERVE: &str =
    r#"{"stage":"reserve","request_id":" Reserve-A ","method":"POST","route":"/fixture"}"#;
const BIND: &str = concat!(
    r#"{"stage":"bind","request_id":" Bind-B ","identity":{"subject":" Subject-B ","#,
    r#""scope":"organization","organization":" Org-C ","credential":"owner_key","client":"sdk"}}"#,
);
const FINISH: &str = r#"{"stage":"finish","request_id":" Finish-C ","status":65535}"#;

#[test]
fn audit_event_public_values_round_trip_with_exact_wire_fields() {
    for (encoded, request_id) in [
        (RESERVE, " Reserve-A "),
        (BIND, " Bind-B "),
        (FINISH, " Finish-C "),
    ] {
        let event: Event = serde_json::from_str(encoded).unwrap();
        assert_eq!(event.request_id(), request_id);
        assert_eq!(serde_json::to_string(&event).unwrap(), encoded);
        assert_eq!(serde_json::to_string(&event.clone()).unwrap(), encoded);
    }

    match serde_json::from_str::<Event>(BIND).unwrap() {
        Event::Bind { identity, .. } => assert_eq!(
            identity,
            Identity {
                subject: " Subject-B ".to_owned(),
                scope: Scope::Organization,
                organization: Some(" Org-C ".to_owned()),
                credential: Credential::OwnerKey,
                client: Client::Sdk,
            },
        ),
        variant => panic!("expected Bind, got {variant:?}"),
    }
}

#[test]
fn audit_event_refuses_missing_extra_duplicate_and_mistyped_members() {
    for (encoded, fields) in [
        (RESERVE, &["stage", "request_id", "method", "route"][..]),
        (BIND, &["stage", "request_id", "identity"][..]),
        (FINISH, &["stage", "request_id", "status"][..]),
    ] {
        let value: Value = serde_json::from_str(encoded).unwrap();
        for field in fields {
            let mut missing = value.clone();
            missing.as_object_mut().unwrap().remove(*field);
            assert!(
                serde_json::from_value::<Event>(missing).is_err(),
                "missing {field}"
            );
        }
        let mut extra = value.clone();
        extra["legacy"] = json!(true);
        assert!(
            serde_json::from_value::<Event>(extra).is_err(),
            "extra field"
        );
    }

    let value: Value = serde_json::from_str(BIND).unwrap();
    for field in ["subject", "scope", "credential", "client"] {
        let mut missing = value.clone();
        missing["identity"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Event>(missing).is_err(),
            "missing {field}"
        );
    }
    let mut extra = value;
    extra["identity"]["legacy"] = json!(true);
    assert!(serde_json::from_value::<Event>(extra).is_err());

    for input in [
        r#"{"stage":"Finish","request_id":"id","status":202}"#,
        r#"{"stage":"finish ","request_id":"id","status":202}"#,
        r#"{"stage":"finish","stage":"finish","request_id":"id","status":202}"#,
        r#"{"stage":"finish","request_id":"id","request_id":"other","status":202}"#,
        r#"{"stage":"finish","requestId":"id","status":202}"#,
        r#"{"stage":"finish","request_id":"id","status":65536}"#,
        r#"{"stage":"finish","request_id":"id","status":-1}"#,
        r#"{"stage":"finish","request_id":"id","status":202.5}"#,
        r#"{"stage":"finish","request_id":"id","status":"202"}"#,
        r#"{"stage":"finish","request_id":null,"status":202}"#,
    ] {
        assert!(serde_json::from_str::<Event>(input).is_err(), "{input}");
    }
}

#[test]
fn audit_identity_keeps_literal_labels_and_optional_organization() {
    for (scope, label) in [
        (Scope::Personal, "personal"),
        (Scope::Organization, "organization"),
    ] {
        assert_eq!(serde_json::to_value(scope).unwrap(), label);
        assert_eq!(
            serde_json::from_value::<Scope>(json!(label)).unwrap(),
            scope
        );
    }
    for (credential, label) in [
        (Credential::WebSession, "web_session"),
        (Credential::Bearer, "bearer"),
        (Credential::OwnerKey, "owner_key"),
    ] {
        assert_eq!(serde_json::to_value(credential).unwrap(), label);
        assert_eq!(
            serde_json::from_value::<Credential>(json!(label)).unwrap(),
            credential
        );
    }
    for (client, label) in [
        (Client::Web, "web"),
        (Client::Api, "api"),
        (Client::Cli, "cli"),
        (Client::Sdk, "sdk"),
    ] {
        assert_eq!(serde_json::to_value(client).unwrap(), label);
        assert_eq!(
            serde_json::from_value::<Client>(json!(label)).unwrap(),
            client
        );
    }

    let missing = json!({
        "subject": " subject ",
        "scope": "organization",
        "credential": "bearer",
        "client": "cli"
    });
    let mut null = missing.clone();
    null["organization"] = Value::Null;
    let identity: Identity = serde_json::from_value(missing).unwrap();
    assert_eq!(identity.organization, None);
    assert_eq!(
        serde_json::from_value::<Identity>(null.clone()).unwrap(),
        identity
    );
    assert_eq!(serde_json::to_value(&identity).unwrap(), null);

    for (field, wrong) in [
        ("scope", json!("Organization")),
        ("scope", json!("organization ")),
        ("credential", json!("web-session")),
        ("credential", json!("Bearer")),
        ("client", json!("CLI")),
        ("client", json!("cli ")),
        ("organization", json!(42)),
    ] {
        let mut wrong_identity = null.clone();
        wrong_identity[field] = wrong;
        assert!(
            serde_json::from_value::<Identity>(wrong_identity).is_err(),
            "{field}"
        );
    }
}
