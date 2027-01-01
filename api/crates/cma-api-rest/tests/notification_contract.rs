use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::Request,
    Extension, Router,
};
use cma_api_rest::AuthenticatedSubject;
use cma_notifications::{
    inbox::InboxSubject,
    rules::CredentialClass,
    service::{AdminAudience, AdminMessage, AdminPreview, SendError},
    store::{InboxEntry, InboxPage},
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use serde_json::Value;
use tower::ServiceExt;

use cma_api_rest::notifications::{
    admin_router,
    inbox::{inbox_router, NotificationCredential, NotificationInboxStore},
    AdminNotificationStore,
};

struct Store {
    outcome: Result<(), SendError>,
    missing: bool,
}

impl Store {
    fn admin(&self, caller: &Caller) -> Result<(), SendError> {
        assert_eq!(caller.subject.as_str(), "notification-fixture");
        caller
            .require(Capability::ConfigurePlatform)
            .map_err(|_| SendError::Forbidden)?;
        self.outcome
    }

    fn inbox(&self, owner: InboxSubject<'_>) -> Result<(), SendError> {
        assert_eq!(owner.subject(), "notification-fixture");
        self.outcome
    }
}

#[async_trait::async_trait]
impl AdminNotificationStore for Store {
    async fn preview(
        &self,
        caller: &Caller,
        target: AdminAudience,
        _: i64,
    ) -> Result<AdminPreview, SendError> {
        self.admin(caller)?;
        assert_eq!(target, AdminAudience::Direct("notification-fixture".into()));
        Ok(AdminPreview {
            id: "preview-7".into(),
            recipients: 1,
            expires_at: 1_800_000_600,
        })
    }

    async fn send(
        &self,
        caller: &Caller,
        key: &str,
        preview: &str,
        message: &AdminMessage,
        _: i64,
    ) -> Result<String, SendError> {
        self.admin(caller)?;
        assert_eq!((key, preview), ("send-7", "preview-7"));
        assert_eq!(
            message.target,
            AdminAudience::Direct("notification-fixture".into())
        );
        assert_eq!(message.text, "Scheduled maintenance");
        Ok("item-7".into())
    }

    async fn withdraw(
        &self,
        caller: &Caller,
        key: &str,
        id: &str,
        _: i64,
    ) -> Result<Option<String>, SendError> {
        self.admin(caller)?;
        assert_eq!((key, id), ("withdraw-7", "item-7"));
        Ok((!self.missing).then(|| id.into()))
    }
}

#[async_trait::async_trait]
impl NotificationInboxStore for Store {
    async fn list(
        &self,
        owner: InboxSubject<'_>,
        cursor: Option<&str>,
        _: i64,
    ) -> Result<InboxPage, SendError> {
        self.inbox(owner)?;
        assert_eq!(cursor, Some("page-7"));
        Ok(InboxPage {
            items: vec![fixture_item()],
            unread_count: 1,
            watermark: Some("through-7".into()),
            next: None,
        })
    }

    async fn open(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<InboxEntry>, SendError> {
        self.inbox(owner)?;
        assert_eq!(id, "item-7");
        Ok((!self.missing).then(fixture_item))
    }

    async fn mark_read(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<()>, SendError> {
        self.inbox(owner)?;
        assert_eq!(id, "item-7");
        Ok((!self.missing).then_some(()))
    }

    async fn mark_all_read(
        &self,
        owner: InboxSubject<'_>,
        watermark: &str,
    ) -> Result<Option<()>, SendError> {
        self.inbox(owner)?;
        assert_eq!(watermark, "through-7");
        Ok(Some(()))
    }

    async fn present(
        &self,
        owner: InboxSubject<'_>,
        id: &str,
        _: i64,
    ) -> Result<Option<i64>, SendError> {
        self.inbox(owner)?;
        assert_eq!(id, "item-7");
        Ok((!self.missing).then_some(1_800_000_000_000))
    }
}

fn fixture_item() -> InboxEntry {
    InboxEntry {
        id: "item-7".into(),
        text: "Scheduled maintenance".into(),
        read: false,
        link: None,
    }
}

fn scenario(name: &str) -> Router {
    let (route_group, mode) = name
        .strip_prefix("notification_")
        .and_then(|name| name.split_once('_'))
        .expect("Notifications scenario");
    let subject = "notification-fixture";
    let outcome = match mode {
        "ok" | "anonymous" | "forbidden" | "missing" => Ok(()),
        "unavailable" => Err(SendError::Unavailable),
        "invalid" => Err(SendError::Invalid),
        "reconfirm" => Err(SendError::Reconfirm),
        "no_recipients" => Err(SendError::NoRecipients),
        "conflict" => Err(SendError::Conflict),
        "capacity" => Err(SendError::Capacity),
        _ => panic!("unknown notification outcome {mode}"),
    };
    let store = Arc::new(Store {
        outcome,
        missing: mode == "missing",
    });
    let router = match route_group {
        "admin" => admin_router(store),
        "inbox" => {
            let router = inbox_router(store);
            if matches!(mode, "anonymous" | "forbidden") {
                router
            } else {
                router.layer(Extension(NotificationCredential {
                    subject: SubjectId::new(subject),
                    class: CredentialClass::Key,
                }))
            }
        }
        _ => panic!("unknown notification route group {route_group}"),
    };
    let authorization = if route_group == "admin" && mode != "forbidden" {
        Authorization::new([Capability::ConfigurePlatform])
    } else {
        Authorization::none()
    };
    if mode == "anonymous" {
        router
    } else {
        router
            .layer(Extension(AuthenticatedSubject(SubjectId::new(subject))))
            .layer(Extension(authorization))
    }
}

// The Layer 1 inventory consumes the same operation and problem fixture. Run
// its HTTP cases here, where the Notifications domain ports are dependencies.
#[tokio::test]
async fn notifications_match_the_shared_public_contract() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../layer1-public/tests/fixtures/public-contract/notifications.json"
    ))
    .unwrap();
    assert_eq!(fixture["version"], 1);
    let cases = fixture["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let request = &case["request"];
        let mut builder = Request::builder()
            .method(request["method"].as_str().unwrap())
            .uri(request["path"].as_str().unwrap());
        for (name, value) in request["headers"].as_object().unwrap() {
            builder = builder.header(name.as_str(), value.as_str().unwrap());
        }
        let body = request.get("body").map_or_else(Body::empty, |body| {
            Body::from(serde_json::to_vec(body).unwrap())
        });
        let response = scenario(case["scenario"].as_str().unwrap())
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let expected = &case["response"];
        assert_eq!(
            Some(u64::from(response.status().as_u16())),
            expected["status"].as_u64(),
            "{id}"
        );
        let mut headers = response.headers().clone();
        headers.remove(axum::http::header::CONTENT_LENGTH);
        let expected_headers = expected["headers"].as_object().unwrap();
        assert_eq!(headers.len(), expected_headers.len(), "{id}");
        for (name, value) in expected_headers {
            assert_eq!(
                headers
                    .get(name.as_str())
                    .and_then(|value| value.to_str().ok()),
                value.as_str(),
                "{id} {name}"
            );
        }
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        match expected["bodyKind"].as_str().unwrap() {
            "empty" => {
                assert!(expected["body"].is_null(), "{id}");
                assert!(bytes.is_empty(), "{id}");
            }
            "json" => assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap(),
                expected["body"],
                "{id}"
            ),
            kind => panic!("{id} does not support response body kind {kind}"),
        }
    }
    eprintln!("Replayed {} Notifications cases", cases.len());
}
