//! Mount the two notification route groups on the authenticated application.

#[path = "copy.rs"]
mod copy;

use std::sync::Arc;

use axum::{
    extract::Request,
    middleware::{self, Next},
    response::Response,
    Router,
};
use cma_auth::auth::notification_credential::{
    NotificationCredentialClass, NotificationOwnerCredential,
};
use cma_notifications::{
    rules::{Audience, CredentialClass},
    service::RecipientStanding,
    store::{AdminAuthority, InboxAuthority, MongoInbox, MongoNotifications},
};
use layer1_public::rest::notifications::{
    admin_router,
    inbox::{inbox_router, NotificationCredential},
};
use layer2_core::SubjectId;
use mongodb::{ClientSession, Database};

use crate::store::{account_deletions, directory::MongoUserDirectoryStore};

struct Authority {
    database: Database,
    directory: Arc<MongoUserDirectoryStore>,
    model: Option<Arc<crate::store::MongoSandboxStore>>,
}

#[async_trait::async_trait]
impl AdminAuthority for Authority {
    // formal: core — Supply the authoritative same-session Account fence result. | cma_notifications::service::notification_write_admission
    async fn fence(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        account_deletions::fence_subject_in_session(&self.database, subject, session)
            .await
            .map(standing)
    }

    // formal: core — Count the exact audience plan with the retained directory and caller session. | cma_notifications::service::plan_admin_preview
    async fn count(
        &self,
        audience: Audience<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<u64> {
        self.directory
            .count_notification_audience(audience, session)
            .await
    }

    // formal: core — Supply the directory's retained registration to the notification visibility rule. | cma_notifications::rules::visible
    async fn registration(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<(String, i64)>> {
        self.directory
            .notification_registration(subject, session)
            .await
    }
}

#[async_trait::async_trait]
impl InboxAuthority for Authority {
    // formal: core — Supply the matching authoritative standing from the inbox snapshot. | cma_notifications::service::notification_write_admission
    async fn standing(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        account_deletions::erasing_in_session(&self.database, subject, session)
            .await
            .map(standing)
    }

    // formal: core — Borrow the verified recipient and exact retained cause. | cma_notifications::triggers::plan_automatic_copy
    async fn automatic_copy(
        &self,
        subject: &SubjectId,
        kind: &str,
        object: &str,
        cause: &mongodb::bson::Bson,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<
        Option<(String, Option<cma_notifications::service::NotificationLink>)>,
    > {
        let Some(model) = &self.model else {
            return Ok(None);
        };
        copy::automatic(model, subject, kind, object, cause, session).await
    }
}

// formal: no decision — Project each Account standing tag to its Notifications counterpart.
fn standing(erasing: bool) -> RecipientStanding {
    match erasing {
        true => RecipientStanding::Erasing,
        false => RecipientStanding::Clear,
    }
}

// formal: core — Install only the credential evidence supplied by Auth on the original request. | layer1_public::rest::notifications::inbox::inbox_request_owner
async fn attach_credential(mut request: Request, next: Next) -> Response {
    if let Some(evidence) = request.extensions().get::<NotificationOwnerCredential>() {
        let credential = NotificationCredential {
            subject: evidence.subject().clone(),
            class: match evidence.class() {
                NotificationCredentialClass::Browser => CredentialClass::PersonBrowser,
                NotificationCredentialClass::PersonalKey => CredentialClass::Key,
            },
        };
        request.extensions_mut().insert(credential);
    }
    next.run(request).await
}

// formal: blocked — Mount both notification route groups when the supplied switch is enabled. | Axum router and middleware | Leave the router empty when off and mount the authenticated inbox and admin paths when on. | composition::notifications::routes::tests::one_switch_mounts_the_inbox_and_admin_routes
pub(in crate::composition) fn router(
    enabled: bool,
    database: &Database,
    directory: Arc<MongoUserDirectoryStore>,
    model: Option<Arc<crate::store::MongoSandboxStore>>,
    page_key: &[u8; 32],
) -> Router {
    if !enabled {
        return Router::new();
    }
    let authority = Arc::new(Authority {
        database: database.clone(),
        directory,
        model,
    });
    let inbox = inbox_router(Arc::new(MongoInbox::new(
        database,
        authority.clone(),
        page_key,
    )))
    .layer(middleware::from_fn(attach_credential));
    let administration = admin_router(Arc::new(MongoNotifications::new(database, authority)));
    inbox.merge(administration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn one_switch_mounts_the_inbox_and_admin_routes() {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
            .await
            .unwrap();
        let database = client.database("notification_router_fixture");
        let users = Arc::new(MongoUserDirectoryStore::handles(&database));
        let routes = [
            (Method::GET, "/api/v1/notifications"),
            (Method::GET, "/api/v1/notifications/example"),
            (Method::PUT, "/api/v1/notifications/example/read"),
            (Method::POST, "/api/v1/notifications/read-all"),
            (Method::PUT, "/api/v1/notifications/example/presentation"),
            (Method::POST, "/api/v1/admin/notifications/preview"),
            (Method::POST, "/api/v1/admin/notifications"),
            (Method::POST, "/api/v1/admin/notifications/example/withdraw"),
        ];
        for (enabled, expected) in [
            (false, StatusCode::NOT_FOUND),
            (true, StatusCode::UNAUTHORIZED),
        ] {
            let app = router(enabled, &database, users.clone(), None, &[3; 32]);
            for (method, path) in &routes {
                let request = Request::builder()
                    .method(method.clone())
                    .uri(*path)
                    .body(Body::empty())
                    .unwrap();
                let response = app.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status(), expected, "{method} {path}");
            }
        }
    }
}
