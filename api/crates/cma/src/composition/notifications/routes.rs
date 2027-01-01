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
    inbox::{inbox_router, NotificationCredential, NotificationInboxStore},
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
    // formal: blocked — Fence the supplied subject with Account erasure and return its standing. | MongoDB transaction | Use the original subject and session and map the Account result without altering driver errors. | composition::notifications::routes::tests::authority_keeps_the_original_subject_and_snapshot
    async fn fence(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        account_deletions::fence_subject_in_session(&self.database, subject, session)
            .await
            .map(standing)
    }

    // formal: blocked — Count the original audience plan in the caller’s session. | MongoDB directory call | Forward the complete direct subject or broadcast cutoff and the original session. | composition::notifications::routes::tests::authority_keeps_the_original_subject_and_snapshot
    async fn count(
        &self,
        audience: Audience<'_>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<u64> {
        self.directory
            .count_notification_audience(audience, session)
            .await
    }

    // formal: blocked — Supply the exact subject’s retained registration. | MongoDB directory call | Forward the original subject and session, preserving a missing row or a driver error. | composition::notifications::routes::tests::authority_keeps_the_original_subject_and_snapshot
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
    // formal: blocked — Read the supplied subject’s Account standing in the inbox snapshot. | MongoDB transaction | Pass the original subject and session and map the Account result without acquiring a new fence. | composition::notifications::routes::tests::authority_keeps_the_original_subject_and_snapshot
    async fn standing(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        account_deletions::erasing_in_session(&self.database, subject, session)
            .await
            .map(standing)
    }

    // formal: blocked — Resolve automatic notice copy for the verified recipient through the original inbox snapshot. | Async Notifications port | Forward the exact subject, notice kind, resource, cause and borrowed session when the resource store is present. | store::sandbox_mongo_integration_tests::agent_log_read_tests::bounded_window_tests::prepared::approvals::approval_suffix_stays_in_the_captured_snapshot_after_resolution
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

// formal: blocked — Install only the credential evidence supplied by Auth on the original request. | Axum request extensions | Preserve the verified subject and the distinct browser and key classes. Without Auth evidence do not attach an inbox credential. | auth::cookie_authorization::tests::notification_credential_tests::inbox_receives_the_exact_auth_credential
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

// formal: no decision — Mount the supplied inbox store with the Auth evidence adapter.
pub(crate) fn authenticated_inbox(store: Arc<dyn NotificationInboxStore>) -> Router {
    inbox_router(store).layer(middleware::from_fn(attach_credential))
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
    let inbox = authenticated_inbox(Arc::new(MongoInbox::new(
        database,
        authority.clone(),
        page_key,
    )));
    let administration = admin_router(Arc::new(MongoNotifications::new(database, authority)));
    inbox.merge(administration)
}

#[cfg(test)]
pub(crate) fn notification_copy_authority_for_test(
    database: &Database,
    model: Option<Arc<crate::store::MongoSandboxStore>>,
) -> impl InboxAuthority {
    Authority {
        database: database.clone(),
        directory: Arc::new(MongoUserDirectoryStore::handles(database)),
        model,
    }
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
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
    async fn authority_keeps_the_original_subject_and_snapshot() {
        use crate::store::account_deletions::MongoAccountDeletionStore;
        use layer2_core::{account_deletion::subject_hash, PublicIdentity, UserDirectoryStore};
        use mongodb::bson::{doc, DateTime, Document};

        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!(
            "notice_authority_{}",
            uuid::Uuid::new_v4().simple()
        ));
        MongoAccountDeletionStore::open(&database).await.unwrap();
        let directory = Arc::new(MongoUserDirectoryStore::handles(&database));
        let recipient = SubjectId::new("recipient");
        let other = SubjectId::new("other");
        directory
            .observe(&PublicIdentity {
                subject: recipient.clone(),
                display_name: None,
                avatar_url: None,
            })
            .await
            .unwrap();
        let first_seen = directory
            .user(&recipient)
            .await
            .unwrap()
            .unwrap()
            .first_seen_at;
        let first_second = DateTime::parse_rfc3339_str(first_seen)
            .unwrap()
            .timestamp_millis()
            .div_euclid(1000);
        let authority = Authority {
            database: database.clone(),
            directory,
            model: None,
        };
        let admissions = database.collection::<Document>("sandbox_admissions");
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();

        assert_eq!(
            authority
                .count(Audience::Direct(recipient.as_str()), &mut session)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            authority
                .count(Audience::Direct(other.as_str()), &mut session)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            authority
                .count(Audience::Broadcast(first_second - 1), &mut session)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            authority
                .count(Audience::Broadcast(first_second), &mut session)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            authority
                .registration(&recipient, &mut session)
                .await
                .unwrap(),
            Some((recipient.as_str().to_owned(), first_second))
        );
        assert_eq!(
            authority.registration(&other, &mut session).await.unwrap(),
            None
        );

        database
            .collection::<Document>(account_deletions::RECORDS)
            .insert_one(doc! { "subject_hash": subject_hash(&recipient), "status": "pending" })
            .session(&mut session)
            .await
            .unwrap();
        assert_eq!(
            authority.standing(&recipient, &mut session).await.unwrap(),
            RecipientStanding::Erasing
        );
        assert_eq!(
            authority.standing(&other, &mut session).await.unwrap(),
            RecipientStanding::Clear
        );
        assert_eq!(
            admissions
                .count_documents(doc! {})
                .session(&mut session)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            authority.fence(&recipient, &mut session).await.unwrap(),
            RecipientStanding::Erasing
        );
        assert!(admissions
            .find_one(doc! { "_id": recipient.as_str() })
            .session(&mut session)
            .await
            .unwrap()
            .is_some());
        session.abort_transaction().await.unwrap();
        assert_eq!(admissions.count_documents(doc! {}).await.unwrap(), 0);
        database.drop().await.unwrap();
    }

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
