use crate::build_stamp_decision::{
    build_git_version_valid, build_http_status, build_sha_valid, build_stamp_valid,
    release_core_valid, release_suffix_valid, release_version_valid,
};
use axum::{
    extract::State,
    http::{header::CACHE_CONTROL, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use serde::Serialize;

const PATH: &str = "/api/v1/build-info";

#[derive(Clone, Copy, Serialize)]
pub struct BuildInfo {
    version: &'static str,
    source_sha: &'static str,
}

impl BuildInfo {
    // formal: core — Split supplied stamp components, validate their grammar, and preserve the original fields. | build_stamp_decision::build_stamp_valid
    pub fn from_stamp(
        version: Option<&'static str>,
        source_sha: Option<&'static str>,
    ) -> Option<Self> {
        let version = version?;
        let source_sha = source_sha?;
        let valid_revision = build_sha_valid(source_sha.as_bytes());
        let valid_git =
            valid_revision && build_git_version_valid(version.as_bytes(), source_sha.as_bytes());
        let release = valid_revision && !valid_git && is_release_version(version);
        build_stamp_valid(valid_revision, valid_git, release).then_some(Self {
            version,
            source_sha,
        })
    }
}

// Match the release-version grammar used by the promotable Web build.
// formal: blocked — Split at the first metadata and prerelease delimiters; apply exact core and suffix rules. | observation_boundary::build_info_wire_boundaries
fn is_release_version(version: &str) -> bool {
    let mut metadata = version.splitn(2, '+');
    let mut prerelease = metadata.next().unwrap_or_default().splitn(2, '-');
    let core = prerelease.next().unwrap_or_default();
    release_version_valid(
        release_core_valid(core.as_bytes()),
        prerelease
            .next()
            .map(|part| release_suffix_valid(part.as_bytes())),
        metadata
            .next()
            .map(|part| release_suffix_valid(part.as_bytes())),
    )
}

// formal: blocked — Register the existing route using axum state. | observation_boundary::build_info_wire_boundaries
pub fn build_info_router(stamp: Option<BuildInfo>) -> Router {
    Router::new().route(PATH, get(build_info)).with_state(stamp)
}

// formal: blocked — Serialize the optional stamp and map the proved status to the HTTP response. | observation_boundary::build_info_wire_boundaries
async fn build_info(State(stamp): State<Option<BuildInfo>>) -> impl IntoResponse {
    let status =
        StatusCode::from_u16(build_http_status(stamp.is_some())).expect("valid HTTP status");
    (status, [(CACHE_CONTROL, "no-store")], Json(stamp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request},
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    const REVISION: &str = "1234567890abcdef1234567890abcdef12345678";

    async fn get(router: Router) -> (StatusCode, Value) {
        let response = router
            .oneshot(Request::get(PATH).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn agent_manager_build_info_exposes_only_the_stamped_release_without_auth() {
        let app = build_info_router(BuildInfo::from_stamp(Some("0.22.34"), Some(REVISION)));
        assert_eq!(
            get(app.clone()).await,
            (
                StatusCode::OK,
                json!({ "version": "0.22.34", "source_sha": REVISION })
            )
        );
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(PATH)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn agent_manager_build_info_accepts_release_suffixes_and_its_own_git_prefix() {
        for version in ["v0.22.34-rc.1+preview.2", "git-1234567890ab"] {
            assert_eq!(
                get(build_info_router(BuildInfo::from_stamp(
                    Some(version),
                    Some(REVISION)
                )))
                .await,
                (
                    StatusCode::OK,
                    json!({ "version": version, "source_sha": REVISION })
                )
            );
        }
    }

    #[tokio::test]
    async fn agent_manager_build_info_is_unavailable_for_unusable_stamps() {
        for (version, revision) in [
            (None, Some(REVISION)),
            (Some("0.22.34"), None),
            (Some("bad version"), Some(REVISION)),
            (Some("node.example.test"), Some(REVISION)),
            (Some("git-234567890abc"), Some(REVISION)),
            (Some("0.22.34-"), Some(REVISION)),
            (Some("0.22.34+"), Some(REVISION)),
            (Some("0.22.34"), Some("development")),
            (
                Some("0.22.34"),
                Some("0000000000000000000000000000000000000000"),
            ),
        ] {
            assert_eq!(
                get(build_info_router(BuildInfo::from_stamp(version, revision))).await,
                (StatusCode::SERVICE_UNAVAILABLE, Value::Null)
            );
        }
    }
}
