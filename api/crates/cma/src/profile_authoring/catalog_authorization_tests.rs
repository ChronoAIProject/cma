use super::*;

const CATALOG_SCOPE_REFUSAL: &str =
    "API key scope forbidden: API key does not have access to this service";

#[tokio::test]
async fn catalog_scope_refusal_preserves_request_authority_at_search_and_version_reads() {
    let search = format!("{SKILLS}/skill-search");
    let versions = format!("{SKILLS}/skills/research/versions");
    let tokens = TestTokens::new(Some("unrelated-stored-authority"));
    let credential = AuthoringCredential::new("request-authority".into());
    for refused_read in [&search, &versions] {
        let upstream = Upstream::start().await;
        upstream.skills(json!([{"guid":"research","name":"Research"}]), false, None);
        upstream.versions("research", json!([{"version":"1.2","isDeprecated":false}]));
        upstream.response(
            refused_read,
            403,
            json!({
                "error": "api_key_scope_forbidden",
                "error_code": 9000,
                "message": CATALOG_SCOPE_REFUSAL,
            }),
        );
        let source = upstream.source(Some(tokens.clone()));
        assert_eq!(
            source.skills(&owner(), &query(), Some(&credential)).await,
            Err(AuthoringSourceError::SkillsAuthorizationRequired)
        );
        let calls = upstream.seen();
        assert_eq!(calls.last().unwrap().path, *refused_read);
        assert_eq!(calls.len(), if refused_read == &search { 1 } else { 2 });
        assert!(calls
            .iter()
            .all(|call| { call.authorization.as_deref() == Some("Bearer request-authority") }));
        assert!(tokens.owners.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_node_scope_refusal_is_not_a_catalog_consent_request() {
    let upstream = Upstream::start().await;
    upstream.response(
        &format!("{SKILLS}/skill-search"),
        403,
        json!({
            "error": "api_key_scope_forbidden",
            "message": "API key scope forbidden: API key does not have access to this node",
        }),
    );
    assert_eq!(
        upstream.source(None).skills(&owner(), &query(), None).await,
        Err(AuthoringSourceError::Unavailable(
            "skill search answered HTTP 403".into()
        ))
    );
}

#[tokio::test]
async fn requestable_service_view_is_negotiated_and_uses_presented_owner_authority() {
    use layer2_core::profiles::authoring::{with_requestable_catalog, ProfileAuthoringService};
    use layer2_core::sandbox::{
        agent_access::AgentAccessError,
        agent_access_catalog::{RequestableCatalog, RequestableCatalogSource, RequestableService},
    };
    use tower::ServiceExt as _;

    struct Catalog {
        id: String,
    }
    #[async_trait::async_trait]
    impl RequestableCatalogSource for Catalog {
        async fn requestable_catalog(
            &self,
            subject: &SubjectId,
            credential: Option<&AuthoringCredential>,
        ) -> Result<RequestableCatalog, AgentAccessError> {
            assert_eq!(*subject, owner());
            assert!(credential.is_some_and(|value| value.value() == "fixture-request-authority"));
            RequestableCatalog::new(vec![RequestableService {
                catalog_id: self.id.clone(),
                slug: "lean4human".into(),
                name: "Lean4Human".into(),
                approval_fingerprint: "a".repeat(64),
            }])
        }
    }

    let upstream = Upstream::start().await;
    upstream.response(
        "/api/v1/services",
        200,
        json!({"services":[{"id":"retained","slug":"retained","name":"Retained","is_active":true}]}),
    );
    let catalog_id = uuid::Uuid::new_v4().to_string();
    for enabled in [false, true] {
        let source = upstream.source(Some(TestTokens::new(Some("fixture-owner-authority"))));
        let service = ProfileAuthoringService::new(
            crate::profile_policy::profile_route_policy().capacity_bounds,
            Arc::new(source),
        );
        let service = if enabled {
            with_requestable_catalog(
                service,
                Arc::new(Catalog {
                    id: catalog_id.clone(),
                }),
            )
        } else {
            service
        };
        let auth = AuthState::in_memory(
            crate::auth::http_projection::PROJECTION,
            AuthMode::Trusted {
                subject: owner().to_string(),
            },
            None,
        );
        let router =
            crate::rest_router(layer1_public::rest::profile_authoring_router(service, None))
                .layer(axum::middleware::from_fn_with_state(
                    auth,
                    crate::auth::attach_subject,
                ))
                .layer(axum::Extension(layer1_public::DelegatedCredential::new(
                    "fixture-request-authority".into(),
                )));
        for view in ["", "?view=requestable"] {
            let response = router
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .uri(format!("/api/v1/profile-authoring/services{view}"))
                        .body(axum::body::Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let value: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 262_144)
                    .await
                    .unwrap(),
            )
            .unwrap();
            if enabled && !view.is_empty() {
                assert_eq!(
                    value,
                    json!({"view":"requestable","complete":true,
                        "items":[{"id":"lean4human","catalog_id":catalog_id,"name":"Lean4Human"}]})
                );
            } else {
                assert_eq!(
                    value,
                    json!([{"id":"retained","catalog_id":"retained","name":"Retained"}])
                );
            }
        }
    }
}
