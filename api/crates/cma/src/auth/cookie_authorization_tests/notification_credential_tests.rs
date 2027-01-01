use super::*;
use axum::{body::Body, http::Request};
use cma_notifications::{
    inbox::InboxSubject,
    rules::CredentialClass,
    service::SendError,
    store::{InboxEntry, InboxPage},
};
use layer1_public::rest::notifications::inbox::NotificationInboxStore;
use tower::ServiceExt;

#[derive(Default)]
struct InboxReads(std::sync::Mutex<Vec<(String, CredentialClass)>>);

#[async_trait::async_trait]
impl NotificationInboxStore for InboxReads {
    async fn list(
        &self,
        owner: InboxSubject<'_>,
        cursor: Option<&str>,
        _: i64,
    ) -> Result<InboxPage, SendError> {
        assert!(cursor.is_none());
        self.0
            .lock()
            .unwrap()
            .push((owner.subject().into(), owner.class()));
        Ok(InboxPage {
            items: vec![],
            unread_count: 0,
            watermark: None,
            next: None,
        })
    }

    async fn open(
        &self,
        _: InboxSubject<'_>,
        _: &str,
        _: i64,
    ) -> Result<Option<InboxEntry>, SendError> {
        panic!("expected an inbox list")
    }

    async fn mark_read(
        &self,
        _: InboxSubject<'_>,
        _: &str,
        _: i64,
    ) -> Result<Option<()>, SendError> {
        panic!("expected an inbox list")
    }

    async fn mark_all_read(&self, _: InboxSubject<'_>, _: &str) -> Result<Option<()>, SendError> {
        panic!("expected an inbox list")
    }

    async fn present(
        &self,
        _: InboxSubject<'_>,
        _: &str,
        _: i64,
    ) -> Result<Option<i64>, SendError> {
        panic!("expected an inbox list")
    }
}

#[tokio::test]
async fn inbox_receives_the_exact_auth_credential() {
    let fixture = Fixture::new().await;
    fixture.seed().await;
    let auth = AuthState::with_store(
        crate::auth::http_projection::PROJECTION,
        fixture.auth.fixture_mode().clone(),
        None,
        fixture.store.clone(),
    )
    .with_agent_key_service(Some("cma-service".into()));
    let login = auth
        .issue_browser_login(SubjectId::new("owner"))
        .await
        .unwrap();
    let observed = Arc::new(InboxReads::default());
    let app = crate::composition::authenticated_inbox(observed.clone()).layer(
        axum::middleware::from_fn_with_state(auth, crate::auth::attach_subject),
    );

    let list = |name, value: String| {
        let app = app.clone();
        async move {
            let request = Request::get("/api/v1/notifications")
                .header(name, value)
                .body(Body::empty())
                .unwrap();
            app.oneshot(request).await.unwrap().status()
        }
    };
    assert_eq!(
        list(header::COOKIE, format!("cma_session={login}")).await,
        StatusCode::OK
    );

    *fixture.control.introspection.write().await = Reply::json(json!({
        "active": true, "sub": "key-owner", "token_type": "api_key",
        "aud": "cma-service", "scope": "proxy", "jti": "fixture-key",
        "permissions": ["cma:sandbox:use"]
    }));
    let key = format!("Bearer nyx_{}", uuid::Uuid::new_v4().simple());
    assert_eq!(list(header::AUTHORIZATION, key).await, StatusCode::OK);
    *fixture.control.introspection.write().await = Reply::json(json!({
        "active": true, "sub": "key-owner", "token_type": "api_key",
        "aud": "cma-service", "scope": "proxy",
        "permissions": ["cma:sandbox:use"]
    }));
    let key_without_custody = format!("Bearer nyx_{}", uuid::Uuid::new_v4().simple());
    assert_eq!(
        list(header::AUTHORIZATION, key_without_custody).await,
        StatusCode::FORBIDDEN,
    );
    assert_eq!(
        *observed.0.lock().unwrap(),
        [
            (String::from("owner"), CredentialClass::PersonBrowser),
            (String::from("key-owner"), CredentialClass::Key),
        ]
    );
}
