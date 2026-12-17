//! Single-owner administration. Keep owner identifiers out of URLs and access logs.

use axum::extract::rejection::JsonRejection;
use layer2_core::{platform_service::OwnerSandboxQuota, SubjectId};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;

use super::{AuthenticatedCaller, Capability, Failure, Json, SettingsState, State};

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SandboxQuotaLookup {
    /// Exact owner subject, 1 to 256 UTF-8 bytes without controls or edge whitespace.
    #[schema(min_length = 1, max_length = 256)]
    owner_id: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SandboxQuotaChange {
    /// Exact owner subject, 1 to 256 UTF-8 bytes without controls or edge whitespace.
    #[schema(min_length = 1, max_length = 256)]
    owner_id: String,
    #[schema(minimum = 0, maximum = 9007199254740990_u64)]
    expected_revision: u64,
    /// Null restores the default. Zero prevents new Sandboxes for this owner.
    #[serde(deserialize_with = "required_nullable")]
    #[schema(required = true, minimum = 0, maximum = 65535)]
    limit: Option<u16>,
}

fn required_nullable<'de, D: Deserializer<'de>>(value: D) -> Result<Option<u16>, D::Error> {
    Option::<u16>::deserialize(value)
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SandboxQuotaView {
    owner_id: String,
    revision: u64,
    default_limit: u16,
    #[schema(required = true)]
    override_limit: Option<u16>,
    /// Includes any independent public registration cap.
    effective_limit: u16,
}

impl From<OwnerSandboxQuota> for SandboxQuotaView {
    fn from(value: OwnerSandboxQuota) -> Self {
        Self {
            owner_id: value.owner.0,
            revision: value.revision,
            default_limit: value.default_limit,
            override_limit: value.override_limit,
            effective_limit: value.effective_limit,
        }
    }
}

#[utoipa::path(post, path = "/api/v1/admin/settings/sandbox-quotas/lookup",
    tag = "administration", request_body = SandboxQuotaLookup,
    responses((status = 200, body = SandboxQuotaView),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)))]
pub(crate) async fn lookup_sandbox_quota(
    State(state): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<SandboxQuotaLookup>, JsonRejection>,
) -> Result<Json<SandboxQuotaView>, Failure> {
    caller.require(Capability::ConfigurePlatform)?;
    let Json(body) = body.map_err(Failure::body)?;
    let quota = state
        .service
        .sandbox_quota(&caller, SubjectId::new(body.owner_id))
        .await?;
    Ok(Json(quota.into()))
}

#[utoipa::path(put, path = "/api/v1/admin/settings/sandbox-quotas",
    tag = "administration", request_body = SandboxQuotaChange,
    responses((status = 200, body = SandboxQuotaView),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)))]
pub(crate) async fn change_sandbox_quota(
    State(state): State<SettingsState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Result<Json<SandboxQuotaChange>, JsonRejection>,
) -> Result<Json<SandboxQuotaView>, Failure> {
    caller.require(Capability::ConfigurePlatform)?;
    let Json(body) = body.map_err(Failure::body)?;
    let quota = state
        .service
        .change_sandbox_quota(
            &caller,
            SubjectId::new(body.owner_id),
            body.expected_revision,
            body.limit,
        )
        .await?;
    Ok(Json(quota.into()))
}
