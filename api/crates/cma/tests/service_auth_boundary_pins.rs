//! Deterministic offline Agent Manager boundary pins for `cma-service-auth`.
//!
//! Pins the request-audit route and permission literals consumed by Agent
//! Manager alongside the MongoDB authority re-export and mode-parsing contract.
//! Distinct from `cma-am-auth` Layer 1 auth projection rules.

use cma_service_auth::{
    mongodb_authority::{
        is_readonly_get_parameter_privilege, verify_shared_schema, MongoAuthorityMode,
    },
    request_audit::{Client, Credential, Event, Identity, Scope, PATH, WRITE_PERMISSION},
};
use mongodb::bson::{doc, Document};
use serde_json::json;

fn assert_same_fn<T>(_: T, _: T) {}

#[test]
fn agent_manager_request_audit_literals_and_wire_contract() {
    assert_eq!(PATH, "/api/v1/cmaeg/request-audit");
    assert_eq!(WRITE_PERMISSION, "cma:gateway:audit:write");

    let reserve: Event = serde_json::from_value(json!({
        "stage": "reserve",
        "request_id": "00000000-0000-4000-8000-000000000001",
        "method": "POST",
        "route": "/v1/channels",
    }))
    .unwrap();
    assert_eq!(reserve.request_id(), "00000000-0000-4000-8000-000000000001");

    let bind: Event = serde_json::from_value(json!({
        "stage": "bind",
        "request_id": "00000000-0000-4000-8000-000000000001",
        "identity": {
            "subject": "synthetic-user",
            "scope": "organization",
            "organization": "synthetic-org",
            "credential": "bearer",
            "client": "sdk",
        },
    }))
    .unwrap();
    assert_eq!(bind.request_id(), "00000000-0000-4000-8000-000000000001");
    match bind {
        Event::Bind { identity, .. } => {
            assert_eq!(
                identity,
                Identity {
                    subject: "synthetic-user".into(),
                    scope: Scope::Organization,
                    organization: Some("synthetic-org".into()),
                    credential: Credential::Bearer,
                    client: Client::Sdk,
                }
            );
        }
        other => panic!("expected Bind variant, got {other:?}"),
    }

    let finish: Event = serde_json::from_value(json!({
        "stage": "finish",
        "request_id": "00000000-0000-4000-8000-000000000001",
        "status": 202,
    }))
    .unwrap();
    assert_eq!(finish.request_id(), "00000000-0000-4000-8000-000000000001");
}

#[test]
fn agent_manager_mongodb_authority_reexport_and_shared_schema_contract() {
    assert_same_fn(
        verify_shared_schema,
        cma_service_migrations::mongodb_authority::verify_shared_schema,
    );
    assert_same_fn(
        is_readonly_get_parameter_privilege,
        cma_service_migrations::mongodb_authority::is_readonly_get_parameter_privilege,
    );
    assert_eq!(
        MongoAuthorityMode::parse(None),
        Ok(MongoAuthorityMode::Isolated)
    );
    assert_eq!(
        MongoAuthorityMode::parse(Some("isolated")),
        Ok(MongoAuthorityMode::Isolated)
    );
    assert_eq!(
        MongoAuthorityMode::parse(Some("shared-schema")),
        Ok(MongoAuthorityMode::SharedSchema)
    );

    let role = doc! {
        "privileges": [{
            "resource": {"db": "cma", "collection": "agent_manager_lifecycle_migrations"},
            "actions": ["find"],
        }]
    };
    let status = |grants: Vec<Document>| {
        doc! {
            "authInfo": {
                "authenticatedUsers": [{"user": "synthetic_am_runtime", "db": "admin"}],
                "authenticatedUserPrivileges": grants,
            }
        }
    };
    let readonly_cluster = doc! {
        "resource": {"cluster": true},
        "actions": ["getParameter"],
    };
    assert!(is_readonly_get_parameter_privilege(&readonly_cluster));
    assert!(verify_shared_schema(
        &status(vec![
            doc! {
                "resource": {"db": "cma", "collection": "agent_manager_lifecycle_migrations"},
                "actions": ["find"],
            },
            readonly_cluster,
        ]),
        "cma",
        &role,
    )
    .is_ok());
    assert!(verify_shared_schema(
        &status(vec![doc! {
            "resource": {"db": "cma", "collection": "eg_channel_records"},
            "actions": ["find"],
        }]),
        "cma",
        &role,
    )
    .is_err());
}
