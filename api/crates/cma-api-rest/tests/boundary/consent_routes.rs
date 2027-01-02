use axum::{
    body::{to_bytes, Body},
    extract::FromRequestParts,
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use cma_api_rest::rest::{
    consent_routes::*,
    personal_services::{requested, CreationServices, HandleOwner, Review, ServiceReview, Target},
    AgentLifecycleCreateRequest,
};
use layer2_core::{AgentId, ServiceId, SubjectId};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[test]
fn refused_submissions_select_the_exact_resource() {
    for (path, expected) in [
        ("/api/v1/agents", Submission::Create),
        ("/api/v1/sandboxes", Submission::Profile),
        ("/api/v1/agents/{id}/input", Submission::Agent),
        ("/api/v2/agents/{agent_id}/responses", Submission::Agent),
        ("/api/v1/responses", Submission::Conversation),
        ("/api/v2/responses", Submission::Conversation),
        ("/api/v2/responses/", Submission::Unknown),
    ] {
        assert_eq!(submission_route(true, Some(path)), expected);
        assert_eq!(submission_route(false, Some(path)), Submission::Unavailable);
    }
    assert_eq!(submission_route(true, None), Submission::Unavailable);
}

#[test]
fn new_keys_require_both_owner_and_reader() {
    let check = |owner, reader, target| {
        review_route(ReviewInput::Check {
            owner,
            reader,
            target,
        })
    };
    assert_eq!(
        check(true, false, ServiceRequest::Profile),
        ReviewRoute::Skip
    );
    assert_eq!(
        check(false, true, ServiceRequest::Profile),
        ReviewRoute::Skip
    );
    assert_eq!(
        check(true, true, ServiceRequest::Profile),
        ReviewRoute::Consult
    );
    assert_eq!(
        check(true, true, ServiceRequest::Message),
        ReviewRoute::Skip
    );
    for workspace in [true, false] {
        for sandbox in [true, false] {
            let target = ServiceRequest::Creation { workspace, sandbox };
            assert_eq!(
                check(true, true, target),
                if workspace || sandbox {
                    ReviewRoute::Skip
                } else {
                    ReviewRoute::Consult
                }
            );
        }
    }
    for count in [None, Some(0), Some(1)] {
        assert_eq!(
            review_route(ReviewInput::Selected { count }),
            if count == Some(1) {
                ReviewRoute::Selected
            } else {
                ReviewRoute::Defaults
            }
        );
    }
}

#[test]
fn only_creation_conflicts_add_service_instructions() {
    use utoipa::openapi::{Info, OpenApi, Paths};
    let empty = || OpenApi::new(Info::new("Fixture", "1"), Paths::new());
    let reference = json!({"$ref":"#/components/responses/Unavailable"});
    let existing = json!({"schema":{"type":"string"}});
    let extra: OpenApi = serde_json::from_value(json!({
        "openapi":"3.1.0", "info":{"title":"Fixture","version":"1"},
        "paths":{"/api/v2/responses":{"post":{"responses":{
            "403":reference, "409":{"description":"Existing.", "content":{"application/problem+json":existing}}
        }}}}
    })).unwrap();
    let doc = serde_json::to_value(cma_api_rest::rest::openapi::assemble(
        empty(),
        extra,
        empty(),
        empty(),
    ))
    .unwrap();
    for path in [
        "/api/v1/agents",
        "/api/v1/sandboxes",
        "/api/v1/agents/{id}/input",
        "/api/v2/responses",
    ] {
        let responses = &doc["paths"][path]["post"]["responses"];
        let creation = matches!(path, "/api/v1/agents" | "/api/v1/sandboxes");
        let detail = responses["409"]["description"].as_str().unwrap();
        assert_eq!(detail.contains("service_not_allowed"), creation);
        assert!(!responses["403"]["description"]
            .as_str()
            .unwrap_or("")
            .contains("service_not_allowed"));
        assert_eq!(
            consent_response(path, true, false, false, false, false),
            ResponseEdit::Keep
        );
        assert_eq!(
            consent_response(path, true, true, false, false, false),
            ResponseEdit::Extend {
                separator: Separator::PeriodAndSpace,
                services: creation,
                insert_schema: true
            }
        );
    }
    let responses = &doc["paths"]["/api/v2/responses"]["post"]["responses"];
    assert_eq!(responses["403"], reference);
    assert!(responses["409"]["description"]
        .as_str()
        .unwrap()
        .starts_with("Existing. When NyxID"));
    assert_eq!(
        responses["409"]["content"]["application/problem+json"],
        existing
    );
}

#[derive(Default)]
struct Reader(Mutex<Vec<String>>);

#[async_trait::async_trait]
impl ServiceReview for Reader {
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        assert_eq!(owner.as_str(), "owner");
        let name = match target {
            Target::Create(request) => request.name.clone(),
            Target::Sandbox(id, rev) => format!("{id}-{rev}"),
            Target::Message(id) => id.as_str().to_owned(),
        };
        self.0.lock().unwrap().push(name.clone());
        match name.as_str() {
            "empty" => Some(vec![]),
            "absent" => None,
            _ => Some(vec![ServiceId::new(name)]),
        }
    }

    async fn refusal(&self, owner: &SubjectId, target: Target<'_>) -> Option<Response> {
        let name = self.slugs(owner, target).await.unwrap();
        assert_eq!(name.len(), 1);
        Some(StatusCode::CONFLICT.into_response())
    }
}

#[tokio::test]
async fn only_new_keys_reach_the_installed_reader() {
    let reader = Arc::new(Reader::default());
    let extract = |owner, installed| {
        let reader = reader.clone();
        async move {
            let (mut parts, _) = Request::new(()).into_parts();
            if owner {
                parts
                    .extensions
                    .insert(HandleOwner(SubjectId::new("owner")));
            }
            if installed {
                parts.extensions.insert::<Arc<dyn ServiceReview>>(reader);
            }
            Review::from_request_parts(&mut parts, &()).await.unwrap()
        }
    };
    let mut create: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name":"new"})).unwrap();
    for (owner, installed) in [(false, true), (true, false)] {
        assert!(extract(owner, installed)
            .await
            .check(Target::Create(&create))
            .await
            .is_none());
    }
    assert!(extract(true, true)
        .await
        .check(Target::Message(&AgentId("id".into())))
        .await
        .is_none());
    create.workspace_id = Some("w".into());
    assert!(extract(true, true)
        .await
        .check(Target::Create(&create))
        .await
        .is_none());
    create.workspace_id = None;
    create.sandbox_id = Some("s".into());
    assert!(extract(true, true)
        .await
        .check(Target::Create(&create))
        .await
        .is_none());
    assert!(reader.0.lock().unwrap().is_empty());
    create.sandbox_id = None;
    for target in [Target::Create(&create), Target::Sandbox("profile", 2)] {
        assert_eq!(
            extract(true, true)
                .await
                .check(target)
                .await
                .unwrap()
                .status(),
            StatusCode::CONFLICT
        );
    }
    assert_eq!(*reader.0.lock().unwrap(), ["new", "profile-2"]);
}

#[tokio::test]
async fn refused_requests_read_one_target_before_defaulting() {
    let reader = Arc::new(Reader::default());
    for (route, path, body, name, read, keeps_body) in [
        (
            "/api/v1/agents",
            "/api/v1/agents",
            r#"{"name":"new"}"#,
            "new",
            Some("new"),
            false,
        ),
        (
            "/api/v1/sandboxes",
            "/api/v1/sandboxes",
            r#"{"sandbox_profile":{"id":"p","revision":2}}"#,
            "p-2",
            Some("p-2"),
            false,
        ),
        (
            "/api/v1/agents/{id}/input",
            "/api/v1/agents/a/input",
            "untouched",
            "a",
            Some("a"),
            true,
        ),
        (
            "/api/v2/agents/{agent_id}/responses",
            "/api/v2/agents/b/responses",
            "untouched",
            "b",
            Some("b"),
            true,
        ),
        (
            "/api/v1/responses",
            "/api/v1/responses",
            r#"{"conversation":"empty"}"#,
            "default",
            Some("empty"),
            false,
        ),
        (
            "/api/v2/responses",
            "/api/v2/responses",
            r#"{"conversation":{"id":"absent"}}"#,
            "default",
            Some("absent"),
            false,
        ),
        (
            "/api/v2/responses",
            "/api/v2/responses",
            r#"{"conversation":{}}"#,
            "default",
            None,
            false,
        ),
        ("/other", "/other", "unknown", "default", None, false),
    ] {
        let installed: Arc<dyn ServiceReview> = reader.clone();
        let router = Router::new().route(
            route,
            post(move |mut req: axum::extract::Request| async move {
                req.extensions_mut().insert(installed);
                req.extensions_mut()
                    .insert(CreationServices(vec![ServiceId::new("default")]));
                let ids = requested(&SubjectId::new("owner"), &mut req).await.unwrap();
                let left = to_bytes(req.into_body(), 1024).await.unwrap();
                assert_eq!(!left.is_empty(), keeps_body);
                assert_eq!(ids, [ServiceId::new(name)]);
                StatusCode::OK
            }),
        );
        let response = router
            .oneshot(Request::post(path).body(Body::from(body)).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::mem::take(&mut *reader.0.lock().unwrap()),
            read.into_iter().map(str::to_owned).collect::<Vec<_>>()
        );
    }
}
