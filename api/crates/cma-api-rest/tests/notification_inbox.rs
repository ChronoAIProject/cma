use std::sync::{Arc, Mutex};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use cma_api_rest::{
    auth::{AuthMethod, AuthenticatedSubject},
    notifications::inbox::{inbox_router, NotificationCredential, NotificationInboxStore},
};
use cma_notifications::{
    inbox::InboxSubject,
    rules::CredentialClass,
    service::SendError,
    store::{InboxEntry, InboxPage},
};
use cma_types::SubjectId;
use serde_json::{json, Value};
use tower::ServiceExt as _;

#[derive(Default)]
struct Fixture(Mutex<Vec<(String, CredentialClass, String)>>);

impl Fixture {
    fn observed(&self, owner: InboxSubject<'_>, value: &str) {
        self.0
            .lock()
            .unwrap()
            .push((owner.subject().to_owned(), owner.class(), value.to_owned()));
    }
}

#[async_trait::async_trait]
impl NotificationInboxStore for Fixture {
    async fn list(
        &self,
        owner: InboxSubject<'_>,
        cursor: Option<&str>,
        _: i64,
    ) -> Result<InboxPage, SendError> {
        self.observed(owner, cursor.unwrap_or(""));
        Ok(InboxPage {
            items: Vec::new(),
            unread_count: 3,
            watermark: Some("owner:44".into()),
            next: Some("owner:23".into()),
        })
    }

    async fn open(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<InboxEntry>, SendError> {
        self.observed(owner, id);
        Ok((id == "visible").then(|| InboxEntry {
            id: id.into(),
            text: "Maintenance".into(),
            read: false,
            link: None,
        }))
    }

    async fn mark_read(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<()>, SendError> {
        self.observed(owner, id);
        Ok((id == "visible").then_some(()))
    }

    async fn mark_all_read(
        &self,
        owner: InboxSubject<'_>,
        watermark: &str,
    ) -> Result<Option<()>, SendError> {
        self.observed(owner, watermark);
        if watermark == "owner:44" {
            Ok(Some(()))
        } else {
            Err(SendError::Invalid)
        }
    }

    async fn present(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<i64>, SendError> {
        self.observed(owner, id);
        Err(SendError::Unavailable)
    }
}

fn request(method: Method, path: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(body)
        .unwrap()
}

fn subject(request: &mut Request<Body>) {
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(SubjectId::new("owner")));
}

fn credential(request: &mut Request<Body>, name: &str, class: CredentialClass) {
    request.extensions_mut().insert(NotificationCredential {
        subject: SubjectId::new(name),
        class,
    });
}

#[tokio::test]
async fn inbox_custody_refuses_absent_wrong_subject_and_binding_evidence() {
    let store = Arc::new(Fixture::default());
    let app = inbox_router(store.clone());

    let absent = request(Method::GET, "/api/v1/notifications", Body::empty());
    assert_eq!(
        app.clone().oneshot(absent).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    let mut no_credential = request(Method::GET, "/api/v1/notifications", Body::empty());
    subject(&mut no_credential);
    assert_eq!(
        app.clone().oneshot(no_credential).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let mut wrong = request(
        Method::PUT,
        "/api/v1/notifications/visible/read",
        Body::empty(),
    );
    subject(&mut wrong);
    credential(&mut wrong, "different", CredentialClass::Key);
    assert_eq!(
        app.clone().oneshot(wrong).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let mut binding = request(Method::GET, "/api/v1/notifications/visible", Body::empty());
    subject(&mut binding);
    credential(&mut binding, "owner", CredentialClass::Key);
    binding.extensions_mut().insert(AuthMethod::BindingKey {
        binding_id: "synthetic".into(),
    });
    assert_eq!(
        app.oneshot(binding).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert!(store.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn inbox_routes_pass_exact_owner_class_and_request_fields() {
    let store = Arc::new(Fixture::default());
    let app = inbox_router(store.clone());
    let cases = [
        (
            Method::GET,
            "/api/v1/notifications?cursor=owner%3A40",
            "",
            StatusCode::OK,
            CredentialClass::Key,
            "owner:40",
        ),
        (
            Method::GET,
            "/api/v1/notifications/visible",
            "",
            StatusCode::OK,
            CredentialClass::PersonBrowser,
            "visible",
        ),
        (
            Method::GET,
            "/api/v1/notifications/other",
            "",
            StatusCode::NOT_FOUND,
            CredentialClass::Key,
            "other",
        ),
        (
            Method::PUT,
            "/api/v1/notifications/visible/read",
            "",
            StatusCode::NO_CONTENT,
            CredentialClass::Key,
            "visible",
        ),
        (
            Method::POST,
            "/api/v1/notifications/read-all",
            r#"{"watermark":"owner:44"}"#,
            StatusCode::NO_CONTENT,
            CredentialClass::PersonBrowser,
            "owner:44",
        ),
        (
            Method::POST,
            "/api/v1/notifications/read-all",
            r#"{"watermark":"other:44"}"#,
            StatusCode::BAD_REQUEST,
            CredentialClass::PersonBrowser,
            "other:44",
        ),
        (
            Method::PUT,
            "/api/v1/notifications/visible/presentation",
            "",
            StatusCode::SERVICE_UNAVAILABLE,
            CredentialClass::Key,
            "visible",
        ),
    ];
    for (method, path, body, expected, class, observed) in cases {
        let mut req = request(method, path, Body::from(body));
        subject(&mut req);
        credential(&mut req, "owner", class);
        let response = app.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), expected, "{path}");
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert_eq!(
            store.0.lock().unwrap().pop(),
            Some(("owner".into(), class, observed.into()))
        );
        if path.contains("?cursor") {
            let bytes = to_bytes(response.into_body(), 32_768).await.unwrap();
            let page: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                page,
                json!({"items": [], "unread_count": 3, "watermark": "owner:44", "next": "owner:23"})
            );
        }
    }
}

#[tokio::test]
async fn inbox_rejects_request_supplied_owner_fields() {
    let store = Arc::new(Fixture::default());
    let app = inbox_router(store.clone());
    for (mut req, expected) in [
        (
            request(
                Method::GET,
                "/api/v1/notifications?subject=other",
                Body::empty(),
            ),
            StatusCode::BAD_REQUEST,
        ),
        (
            request(
                Method::POST,
                "/api/v1/notifications/read-all",
                Body::from(r#"{"watermark":"owner:44","subject":"other"}"#),
            ),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        subject(&mut req);
        credential(&mut req, "owner", CredentialClass::PersonBrowser);
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), expected);
    }
    assert!(store.0.lock().unwrap().is_empty());
}

#[test]
fn full_openapi_documents_both_authentication_schemes_and_notification_routes() {
    use cma_api_rest::rest::openapi::assemble;
    use utoipa::openapi::{Info, OpenApi, Paths};

    let empty = || OpenApi::new(Info::new("Fixture", "1"), Paths::new());
    let document = serde_json::to_value(assemble(empty(), empty(), empty(), empty())).unwrap();
    for (path, method, statuses) in [
        (
            "/api/v1/notifications",
            "get",
            &["200", "400", "401", "403", "503"][..],
        ),
        (
            "/api/v1/notifications/{id}",
            "get",
            &["200", "401", "403", "404", "503"][..],
        ),
        (
            "/api/v1/notifications/{id}/read",
            "put",
            &["204", "401", "403", "404", "503"][..],
        ),
        (
            "/api/v1/notifications/read-all",
            "post",
            &["204", "400", "401", "403", "503"][..],
        ),
        (
            "/api/v1/notifications/{id}/presentation",
            "put",
            &["204", "401", "403", "404", "503"][..],
        ),
        (
            "/api/v1/admin/notifications/preview",
            "post",
            &["200", "401", "403", "503"][..],
        ),
        (
            "/api/v1/admin/notifications",
            "post",
            &["201", "401", "403", "409", "503"][..],
        ),
        (
            "/api/v1/admin/notifications/{id}/withdraw",
            "post",
            &["200", "401", "403", "404", "409", "503"][..],
        ),
    ] {
        let operation = &document["paths"][path][method];
        assert_eq!(
            operation["security"],
            json!([{"bearerAuth":[]}, {"sessionCookie":[]}]),
            "{method} {path}"
        );
        for status in statuses {
            assert!(
                operation["responses"][*status].is_object(),
                "{method} {path} {status}"
            );
        }
    }
    assert_eq!(
        document["paths"]["/api/v1/notifications"]["get"]["responses"]["200"]["content"]
            ["application/json"]["schema"]["$ref"],
        "#/components/schemas/NotificationPage"
    );
}
