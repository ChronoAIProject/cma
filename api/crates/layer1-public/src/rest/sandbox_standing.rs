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
    use super::*;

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
