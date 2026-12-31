use super::*;
use crate::auth::keys::{scope_plan_fixture, KeyIssuer, KeyIssuerError};
use crate::dependency_test_support::{finish, Peer};
use serde_json::{json, Value};

const PERSONAL: &str = "00000000-0000-4000-8000-000000000001";
const ORG: &str = "00000000-0000-4000-8000-000000000002";
const OTHER: &str = "00000000-0000-4000-8000-000000000003";
const SLUG: &str = "fixture-api";

fn row(id: &str, source: Value, active: bool) -> Value {
    json!({
        "id": id, "slug": SLUG, "is_active": active, "credential_source": source,
        "resource_uri": format!("https://identity.example/api/v1/proxy/s/{SLUG}")
    })
}

fn consent_row(service: &str, rows: &[Value]) -> Result<String, StoreError> {
    let wanted = ServiceId::new(service);
    let result = protocol::resolve(
        &BTreeSet::from([wanted.clone()]),
        serde_json::from_value(json!(rows)).unwrap(),
        &Url::parse("https://identity.example").unwrap(),
    )?;
    Ok(result[&wanted].id.clone())
}

#[test]
fn personal_and_organization_connection_choose_personal_in_both_orders() {
    let personal = row(PERSONAL, json!({"type":"personal"}), true);
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    for rows in [[personal.clone(), org.clone()], [org, personal]] {
        assert_eq!(consent_row(SLUG, &rows).unwrap(), PERSONAL);
    }
}

// Use the same provider reply for consent and the actual Sandbox key preparation.
// Observe the exact ID sent to NyxID. No key is dispatched.
async fn check_both(service: &str, rows: &[Value], expected: Option<&str>) {
    let consent = consent_row(service, rows);
    if let Some(id) = expected {
        assert_eq!(consent.unwrap(), id);
    } else {
        assert!(matches!(consent, Err(StoreError::Unavailable(_))));
    }
    check_key(service, json!(rows), expected).await;
}

async fn check_key(service: &str, rows: Value, expected: Option<&str>) {
    let mut peer = Peer::start().await;
    let issuer = KeyIssuer::new(reqwest::Client::new(), &peer.origin, "fixture");
    let wanted = ServiceId::new(service);
    let task = tokio::spawn(async move {
        issuer
            .prepare_mint(
                "fixture-key",
                &SubjectId::new("fixture-owner"),
                "fixture",
                &[wanted],
            )
            .await
    });
    let listing = peer.next().await;
    assert_eq!(listing.uri.path(), "/api/v1/user-services");
    listing.json(json!({"services":rows}));
    if let Some(id) = expected {
        let selected = id.to_owned();
        let plan = peer.next().await;
        assert_eq!(plan.uri.path(), "/api/v1/api-keys/scope-plan");
        let request: Value = serde_json::from_slice(&plan.body).unwrap();
        assert_eq!(request, json!({"selected_service_ids":[selected]}));
        plan.json(scope_plan_fixture("fixture-owner", &request, &[]));
        let prepared = finish(task).await.unwrap();
        assert_eq!(prepared.allowed_service_ids(), &[selected]);
        assert_eq!(peer.count(), 2);
    } else {
        assert!(
            matches!(finish(task).await, Err(KeyIssuerError::ServiceNotGranted(id)) if id.as_str() == service)
        );
        assert_eq!(peer.count(), 1);
    }
}

#[tokio::test]
async fn consent_and_sandbox_scope_plan_choose_the_same_connection() {
    let personal = row(PERSONAL, json!({"type":"personal"}), true);
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    let second = row(OTHER, json!({"type":"org","allowed":true}), true);
    let denied = row(OTHER, json!({"type":"org","allowed":false}), true);
    for (left, right, expected) in [
        (&personal, &org, PERSONAL),
        (&org, &personal, PERSONAL),
        (&second, &org, OTHER),
        (&org, &second, ORG),
        (&denied, &personal, PERSONAL),
        (&personal, &denied, PERSONAL),
    ] {
        check_both(SLUG, &[left.clone(), right.clone()], Some(expected)).await;
    }
    let mut collision = personal;
    collision["slug"] = json!(ORG);
    collision["resource_uri"] = json!(format!("https://identity.example/api/v1/proxy/s/{ORG}"));
    check_both(ORG, &[collision, org], Some(ORG)).await;
}

#[tokio::test]
async fn listed_inactive_personal_row_blocks_both_callers_in_either_order() {
    let inactive = row(PERSONAL, json!({"type":"personal"}), false);
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    for rows in [[inactive.clone(), org.clone()], [org, inactive]] {
        check_both(SLUG, &rows, None).await;
    }
}

#[tokio::test]
async fn when_nyxid_omits_the_disabled_personal_row_both_callers_use_the_organization() {
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    check_both(SLUG, &[org], Some(ORG)).await;
}

#[tokio::test]
async fn denied_organization_still_reaches_key_scope_plan_and_preserves_its_refusal() {
    let denied = row(ORG, json!({"type":"org","allowed":false}), true);
    let allowed = row(OTHER, json!({"type":"org","allowed":true}), true);
    let rows = [denied, allowed];
    assert!(consent_row(SLUG, &rows).is_err());
    let mut peer = Peer::start().await;
    let issuer = KeyIssuer::new(reqwest::Client::new(), &peer.origin, "fixture");
    let task = tokio::spawn(async move {
        issuer
            .prepare_mint(
                "fixture-key",
                &SubjectId::new("fixture-owner"),
                "fixture",
                &[ServiceId::new(SLUG)],
            )
            .await
    });
    peer.next().await.json(json!(rows));
    let plan = peer.next().await;
    assert_eq!(plan.uri.path(), "/api/v1/api-keys/scope-plan");
    assert_eq!(
        serde_json::from_slice::<Value>(&plan.body).unwrap(),
        json!({"selected_service_ids":[ORG]})
    );
    plan.respond(403, "");
    assert!(matches!(
        finish(task).await,
        Err(KeyIssuerError::Refused(403))
    ));
    assert_eq!(peer.count(), 2);
}

#[test]
fn consent_only_for_the_other_connection_is_still_missing() {
    let personal = row(PERSONAL, json!({"type":"personal"}), true);
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    let required = BTreeSet::from([ServiceId::new(SLUG)]);
    let services = protocol::resolve(
        &required,
        serde_json::from_value(json!([org, personal])).unwrap(),
        &Url::parse("https://identity.example").unwrap(),
    )
    .unwrap();
    for id in [ORG, PERSONAL] {
        let grant = serde_json::from_value(json!({"client_id":"fixture","scopes":"proxy",
            "allow_all_services":false,"allowed_service_ids":[id],"legacy_unrestricted":false}))
        .unwrap();
        let missing = protocol::missing(Some(&grant), &services).unwrap();
        assert_eq!(missing.contains(&ServiceId::new(SLUG)), id == ORG);
    }
}

#[test]
fn malformed_winner_cannot_fall_through_to_a_valid_organization() {
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    for (field, value) in [
        ("id", "invalid"),
        (
            "resource_uri",
            "https://other.example/api/v1/proxy/s/fixture-api",
        ),
        (
            "resource_uri",
            "https://identity.example/api/v1/proxy/s/another",
        ),
        (
            "resource_uri",
            "https://identity.example/api/v1/proxy/s/fixture-api?q",
        ),
        (
            "resource_uri",
            "https://user@identity.example/api/v1/proxy/s/fixture-api",
        ),
        (
            "resource_uri",
            "https://identity.example/api/v1/proxy/s/fixture-api#f",
        ),
    ] {
        let mut personal = row(PERSONAL, json!({"type":"personal"}), true);
        personal[field] = json!(value);
        assert!(
            consent_row(SLUG, &[org.clone(), personal]).is_err(),
            "{value}"
        );
    }
    let mut invalid_slug = row(PERSONAL, json!({"type":"personal"}), true);
    invalid_slug["slug"] = json!("bad/slug");
    invalid_slug["resource_uri"] = json!("https://identity.example/api/v1/proxy/s/bad/slug");
    assert!(consent_row(PERSONAL, &[invalid_slug]).is_err());
}

#[tokio::test]
async fn only_keys_accept_unspecified_sources_and_rank_them_last() {
    let org = row(ORG, json!({"type":"org","allowed":true}), true);
    for source in [None, Some(json!({"type":"future"}))] {
        let mut legacy = row(OTHER, Value::Null, true);
        if let Some(source) = source {
            legacy["credential_source"] = source;
        } else {
            legacy.as_object_mut().unwrap().remove("credential_source");
        }
        for (rows, expected) in [(json!([legacy]), OTHER), (json!([legacy, org]), ORG)] {
            assert!(serde_json::from_value::<Vec<Service>>(rows.clone()).is_err());
            check_key(SLUG, rows, Some(expected)).await;
        }
    }
}
