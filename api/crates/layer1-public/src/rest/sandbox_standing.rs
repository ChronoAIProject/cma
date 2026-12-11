//! Read financial standing for the verified personal account.
use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    extract::{Extension, RawQuery, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use layer2_core::{account_deletion::OwnerSessionAuthority, SubjectId};
use serde_json::{json, Value};

use super::sandbox_funding_problem::{private_no_store, unavailable};
use crate::{AuthMethod, AuthenticatedCaller};

#[derive(Debug)]
pub struct StandingUnavailable;

#[async_trait::async_trait]
pub trait StandingReader: Send + Sync {
    async fn read(
        &self,
        owner: &SubjectId,
        minimum: Option<u64>,
    ) -> Result<Option<Value>, StandingUnavailable>;
}

pub fn router(reader: Option<Arc<dyn StandingReader>>) -> Router {
    Router::new()
        .route("/api/v1/account/sandbox-standing", get(read))
        .with_state(reader)
        .layer(axum::middleware::map_response(|response| async {
            private_no_store(response)
        }))
}

async fn read(
    State(reader): State<Option<Arc<dyn StandingReader>>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    method: Option<Extension<AuthMethod>>,
    authority: Option<Extension<OwnerSessionAuthority>>,
    RawQuery(query): RawQuery,
    body: Body,
) -> Response {
    if method.is_some()
        || authority.is_none_or(|Extension(authority)| authority.subject() != &caller.subject)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(minimum) = minimum_revision(query.as_deref()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !to_bytes(body, 0).await.is_ok_and(|bytes| bytes.is_empty()) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(reader) = reader else {
        return Json(json!({"enabled":false})).into_response();
    };
    match reader.read(&caller.subject, minimum).await {
        Ok(Some(standing)) => Json(json!({"enabled":true,"standing":standing})).into_response(),
        Ok(None) => Json(json!({"enabled":false})).into_response(),
        Err(StandingUnavailable) => unavailable(),
    }
}

fn minimum_revision(query: Option<&str>) -> Result<Option<u64>, ()> {
    let Some(query) = query.filter(|query| !query.is_empty()) else {
        return Ok(None);
    };
    let mut pairs = url::form_urlencoded::parse(query.as_bytes());
    let (name, value) = pairs.next().ok_or(())?;
    let number = value.parse::<u64>().map_err(|_| ())?;
    if name != "min_standing_revision"
        || pairs.next().is_some()
        || number > i64::MAX as u64
        || number.to_string() != value
    {
        return Err(());
    }
    Ok(Some(number))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use axum::http::{header, Request};
    use layer2_core::{Authorization, Capability};
    use tower::ServiceExt;

    use super::*;

    type ReadCall = (SubjectId, Option<u64>);

    struct FixtureReader {
        calls: Mutex<Vec<ReadCall>>,
        response: Result<Option<Value>, StandingUnavailable>,
    }

    #[async_trait::async_trait]
    impl StandingReader for FixtureReader {
        async fn read(
            &self,
            owner: &SubjectId,
            minimum: Option<u64>,
        ) -> Result<Option<Value>, StandingUnavailable> {
            self.calls.lock().unwrap().push((owner.clone(), minimum));
            self.response
                .as_ref()
                .cloned()
                .map_err(|_| StandingUnavailable)
        }
    }

    fn request(suffix: &str, body: Body, authority: Option<&str>) -> Request<Body> {
        let mut request = Request::builder()
            .uri(format!("/api/v1/account/sandbox-standing{suffix}"))
            .body(body)
            .unwrap();
        let extensions = request.extensions_mut();
        extensions.insert(crate::AuthenticatedSubject(SubjectId::new("owner")));
        extensions.insert(Authorization::new([Capability::UseOwnSandboxes]));
        if let Some(subject) = authority {
            extensions.insert(OwnerSessionAuthority::verified_personal(SubjectId::new(
                subject,
            )));
        }
        request
    }

    #[tokio::test]
    async fn c5_standing_route_projects_only_current_owner_authority() {
        let standing = json!({
            "schema_version": 1,
            "owner_ref": {"issuer":"https://identity.example","subject":"owner","kind":"user"},
            "account_ref": "synthetic-account",
            "service_id": "cma-sandbox",
            "standing_revision": "42",
            "policy_version": "synthetic-policy",
            "funding_state": "restricted",
            "reason_code": "buffer_exceeded",
            "observed_at_ms": "1796880000000",
            "valid_until_ms": "1796880120000",
            "allowed_actions": ["read_history", "download_files", "delete_sandbox", "top_up"],
            "usage_watermark": "synthetic-watermark",
            "top_up_url": "https://identity.example/billing/top-up?return_to=https%3A%2F%2Fcma.example%2Fusage%3Fbilling_return%3D1"
        });
        let reader = Arc::new(FixtureReader {
            calls: Mutex::default(),
            response: Ok(Some(standing.clone())),
        });
        let app = router(Some(reader.clone()));
        let mut binding_request = request("", Body::empty(), Some("owner"));
        binding_request
            .extensions_mut()
            .insert(AuthMethod::BindingKey {
                binding_id: "synthetic-binding".into(),
            });
        for (request, status) in [
            (
                Request::builder()
                    .uri("/api/v1/account/sandbox-standing")
                    .body(Body::empty())
                    .unwrap(),
                StatusCode::UNAUTHORIZED,
            ),
            (request("", Body::empty(), None), StatusCode::FORBIDDEN),
            (binding_request, StatusCode::FORBIDDEN),
            (
                request("", Body::empty(), Some("another-owner")),
                StatusCode::FORBIDDEN,
            ),
            (
                request("?owner_subject=another-owner", Body::empty(), Some("owner")),
                StatusCode::BAD_REQUEST,
            ),
            (
                request("", Body::from("{}"), Some("owner")),
                StatusCode::BAD_REQUEST,
            ),
        ] {
            let result = app.clone().oneshot(request).await.unwrap();
            assert_eq!(result.status(), status);
            assert!(!result.headers().contains_key(header::ETAG));
            assert_eq!(result.headers()[header::CACHE_CONTROL], "private, no-store");
        }
        let options = || request("?min_standing_revision=41", Body::empty(), Some("owner"));
        let off = router(None).oneshot(options()).await.unwrap();
        assert_eq!(off.status(), StatusCode::OK);
        assert_eq!(json_body(off).await, json!({"enabled":false}));
        assert!(reader.calls.lock().unwrap().is_empty());

        let shadow = Arc::new(FixtureReader {
            calls: Mutex::default(),
            response: Ok(None),
        });
        let off = router(Some(shadow.clone()))
            .oneshot(options())
            .await
            .unwrap();
        assert_eq!(off.status(), StatusCode::OK);
        assert_eq!(json_body(off).await, json!({"enabled":false}));
        assert_eq!(
            *shadow.calls.lock().unwrap(),
            [(SubjectId::new("owner"), Some(41))]
        );

        let on = app.oneshot(options()).await.unwrap();
        assert_eq!(on.status(), StatusCode::OK);
        assert_eq!(
            json_body(on).await,
            json!({"enabled":true,"standing":standing})
        );
        assert_eq!(
            *reader.calls.lock().unwrap(),
            [(SubjectId::new("owner"), Some(41))]
        );

        let unavailable = router(Some(Arc::new(FixtureReader {
            calls: Mutex::default(),
            response: Err(StandingUnavailable),
        })))
        .oneshot(options())
        .await
        .unwrap();
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.headers()[header::RETRY_AFTER], "5");
        assert_eq!(
            json_body(unavailable).await["error"]["account_ref"],
            Value::Null
        );
    }

    async fn json_body(response: Response) -> Value {
        assert!(!response.headers().contains_key(header::ETAG));
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn rejects_unknown_duplicate_and_noncanonical_query_fields() {
        assert_eq!(minimum_revision(None), Ok(None));
        assert_eq!(
            minimum_revision(Some("min_standing_revision=42")),
            Ok(Some(42))
        );
        for query in [
            "owner_subject=fixture",
            "min_standing_revision=01",
            "min_standing_revision=-1",
            "min_standing_revision=9223372036854775808",
            "min_standing_revision=2&min_standing_revision=3",
        ] {
            assert!(minimum_revision(Some(query)).is_err(), "{query}");
        }
    }
}
