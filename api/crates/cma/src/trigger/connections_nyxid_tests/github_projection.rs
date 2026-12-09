use super::*;

const CHECKED_AT: &str = "2026-01-01T00:00:00Z";

fn row(id: &str, active: bool, source: Value) -> Value {
    json!({
        "id": id, "slug": format!("api-github-{id}"), "catalog_service_id": "github-catalog",
        "is_active": active, "credential_source": source
    })
}

#[tokio::test]
async fn projects_distinct_grants_with_owner_scoped_account_grouping() {
    let provider = Provider::start().await;
    *provider.state.catalog_reply.lock().unwrap() =
        Reply::json(json!({"services":[{"id":"github-catalog","slug":"api-github"}]}));
    provider
        .state
        .set_services_reply(Reply::json(json!({"services":[
            row("a", true, json!({"type":"personal"})),
            row("b", true, json!({"type":"org","allowed":true})),
            row("c", false, Value::Null),
            row("d", true, json!({"type":"org","allowed":false}))
        ]})));
    for (id, is_active, connection_status) in [
        ("a", true, "active"),
        ("b", true, "active"),
        ("c", true, "revoked"),
    ] {
        provider.state.credential_replies.lock().unwrap().insert(id.into(), Reply::json(json!({
            "id":id, "slug":format!("api-github-{id}"), "catalog_service_id":"github-catalog",
            "label":id, "is_active":is_active, "status":"active", "connection_status":connection_status,
            "credential_type":"oauth2", "granted_scopes": if id == "a" { json!(["read:user"]) } else { Value::Null }
        })));
    }
    *provider.state.github_proxy_scopes.lock().unwrap() = Some(String::new());
    let broker = broker(&provider, Tokens::available());
    let owner = SubjectId::new("visitor");
    let report = broker.github_connections(&owner, true).await;
    let facts = serde_json::to_value(report.facts(&owner, CHECKED_AT)).unwrap();
    assert_eq!(facts["status"], "complete");
    let rows = facts["connections"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["id"], "a");
    assert_eq!(rows[1]["id"], "b");
    assert_eq!(rows[0]["account"]["login"], "fixture-a");
    assert_eq!(rows[1]["account"]["login"], "fixture-b");
    let key = &rows[0]["account"]["account_key"];
    assert_eq!(*key, rows[1]["account"]["account_key"]);
    assert_ne!(
        *key,
        serde_json::to_value(report.facts(&SubjectId::new("other"), CHECKED_AT)).unwrap()
            ["connections"][0]["account"]["account_key"]
    );
    assert_eq!(rows[0]["source"], "personal");
    assert_eq!(rows[1]["source"], "organization");
    assert_eq!(rows[0]["observed_scopes"], json!([]));
    assert_eq!(rows[1]["reported_scopes"], Value::Null);
    assert_eq!(rows[2]["state"], "inactive");
    assert_eq!(rows[2]["source"], "unknown");
    assert_eq!(rows[2]["observed_scopes"], Value::Null);
    assert!(rows[2].get("account").is_none());
    assert_eq!(provider.state.github_proxy_reads.lock().unwrap().len(), 2);
    assert_eq!(provider.state.credential_reads.lock().unwrap().len(), 3);
    assert!(provider.state.creates.lock().unwrap().is_empty());
}

#[tokio::test]
async fn projects_empty_unavailable_and_over_limit_inventory_distinctly() {
    let provider = Provider::start().await;
    *provider.state.catalog_reply.lock().unwrap() =
        Reply::json(json!({"services":[{"id":"github-catalog","slug":"api-github"}]}));
    let broker = broker(&provider, Tokens::available());
    let owner = SubjectId::new("visitor");
    let too_many = (1..=13)
        .map(|i| row(&format!("key-{i}"), true, Value::Null))
        .collect::<Vec<_>>();
    for (reply, status) in [
        (Reply::json(json!({"services":[]})), "complete"),
        (
            Reply::error(StatusCode::FORBIDDEN, "refused"),
            "unavailable",
        ),
        (Reply::json(json!({"services":too_many})), "limit_exceeded"),
    ] {
        provider.state.set_services_reply(reply);
        let report = broker.github_connections(&owner, false).await;
        assert_eq!(
            serde_json::to_value(report.facts(&owner, CHECKED_AT)).unwrap(),
            json!({"status":status, "connections":[]})
        );
        let legacy = serde_json::to_value(report).unwrap();
        if status == "complete" {
            assert_eq!(legacy["connections"], json!([]));
        } else {
            assert!(legacy.get("connections").is_none());
        }
    }
    assert!(provider.state.credential_reads.lock().unwrap().is_empty());
}

#[test]
fn only_matching_evidence_satisfies_an_exact_scope_assessment() {
    use crate::trigger::GitHubScopeCheck;
    for (check, choice, operation, status, scopes, missing) in [
        (
            GitHubScopeCheck::ScopeSatisfied {
                connection_id: "a".into(),
            },
            "a",
            PublicRepositoryWrite,
            "satisfied",
            json!([["public_repo"], ["repo"]]),
            json!([]),
        ),
        (
            GitHubScopeCheck::ScopeSatisfied {
                connection_id: "a".into(),
            },
            "b",
            PublicRepositoryWrite,
            "unknown",
            json!([["public_repo"], ["repo"]]),
            json!([]),
        ),
        (
            GitHubScopeCheck::InsufficientScope {
                connection_id: "a".into(),
                required_scope: "repo",
                manage_url: "https://connections.example/keys/a".into(),
            },
            "a",
            PrivateRepositoryRead,
            "insufficient",
            json!([["repo"]]),
            json!(["private_repository_read"]),
        ),
    ] {
        let assessment = check
            .assessment(choice, operation, CHECKED_AT.into())
            .unwrap();
        let value = serde_json::to_value(assessment).unwrap();
        assert_eq!(value["connection_id"], choice);
        assert_eq!(value["scope_status"], status);
        assert_eq!(value["accepted_scope_sets"], scopes);
        assert_eq!(value["missing_capabilities"], missing);
        assert_eq!(value["repository_status"], "not_checked");
        assert_eq!(value["reference_status"], "not_checked");
    }
    assert!(GitHubScopeCheck::VerificationUnavailable
        .assessment("../other", PrivateRepositoryRead, CHECKED_AT.into())
        .is_none());
}
