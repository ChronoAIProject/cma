//! Cross-owner Profile inventory and retirement.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use layer2_core::profiles::{
    ProfileAdminQuery, ProfileAdminSummary, ProfileKind, ProfileLocator, ProfilePageRequest,
    ProfileVisibility,
};
use layer2_core::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{
    operator_rules::{profile_retirement, ProfileRetirement},
    AuthenticatedCaller,
};

use super::{AdminState, CollectionProblem, ProtectedKind, ProtectedProblem};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProfilePageParams {
    kind: Option<ProfileKind>,
    visibility: Option<ProfileVisibility>,
    owner: Option<String>,
    cursor: Option<String>,
    limit: Option<u16>,
}

impl ProfilePageParams {
    fn into_query(self) -> Result<ProfileAdminQuery, CollectionProblem> {
        let limit = crate::profile_page_limit(
            self.limit,
            self.cursor.as_ref().is_some_and(String::is_empty),
        )
        .ok_or(CollectionProblem::InvalidRequest)?;
        Ok(ProfileAdminQuery {
            kind: self.kind,
            visibility: self.visibility,
            owner: self.owner.map(SubjectId),
            page: ProfilePageRequest {
                limit,
                cursor: self.cursor,
            },
        })
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ProfileSummaryView {
    #[schema(value_type = String)]
    kind: ProfileKind,
    id: String,
    owner: String,
    owner_name: Option<String>,
    name: String,
    #[schema(value_type = String)]
    visibility: ProfileVisibility,
    updated_at: String,
    retired_at: Option<String>,
}

impl From<ProfileAdminSummary> for ProfileSummaryView {
    fn from(value: ProfileAdminSummary) -> Self {
        Self {
            kind: value.kind,
            id: value.id,
            owner: value.owner.0,
            owner_name: None,
            name: value.name,
            visibility: value.visibility,
            updated_at: value.updated_at,
            retired_at: value.retired_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ProfilePageView {
    items: Vec<ProfileSummaryView>,
    next: Option<String>,
}

pub(super) fn routes() -> Router<Arc<AdminState>> {
    Router::new()
        .route("/api/v1/admin/profiles", get(list))
        .route("/api/v1/admin/profiles/{kind}/{id}/retire", post(retire))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/profiles",
    tag = "administration",
    params(
        ("kind" = Option<String>, Query),
        ("visibility" = Option<String>, Query),
        ("owner" = Option<String>, Query),
        ("cursor" = Option<String>, Query),
        ("limit" = Option<u16>, Query)
    ),
    responses((status = 200, body = ProfilePageView), (status = 403, body = crate::rest::ProblemDocument))
)]
pub(crate) async fn list(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    params: Result<Query<ProfilePageParams>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<ProfilePageView>, CollectionProblem> {
    let query = params
        .map_err(|_| CollectionProblem::InvalidRequest)?
        .0
        .into_query()?;
    let page = state.sandboxes.list_profiles(&caller, &query).await?;
    let subjects: Vec<_> = page.items.iter().map(|row| row.owner.clone()).collect();
    let names = super::super::public_names::resolve(&state.users, &subjects).await;
    Ok(Json(ProfilePageView {
        items: page
            .items
            .into_iter()
            .map(|row| {
                let mut view = ProfileSummaryView::from(row);
                view.owner_name = names.get(&view.owner).cloned();
                view
            })
            .collect(),
        next: page.next,
    }))
}

// formal: core — Convert the checked Profile-kind selection without changing the path identity. | operator_rules::profile_retirement
fn locator(kind: &str, id: String) -> Result<ProfileLocator, ProtectedProblem> {
    match profile_retirement(kind, id) {
        Some(ProfileRetirement::Agent(id)) => Ok(ProfileLocator::Agent(AgentProfileId(id))),
        Some(ProfileRetirement::Workspace(id)) => {
            Ok(ProfileLocator::Workspace(WorkspaceProfileId(id)))
        }
        Some(ProfileRetirement::Sandbox(id)) => Ok(ProfileLocator::Sandbox(SandboxProfileId(id))),
        None => Err(ProtectedProblem::Hidden(ProtectedKind::Profile)),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/admin/profiles/{kind}/{id}/retire",
    tag = "administration",
    params(("kind" = String, Path), ("id" = String, Path)),
    responses(
        (status = 200, body = ProfileSummaryView),
        (status = 404, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument)
    )
)]
// formal: core — Submit only a recognized Profile kind with its exact original path ID. | operator_rules::profile_retirement
pub(crate) async fn retire(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((kind, id)): Path<(String, String)>,
) -> Result<Json<ProfileSummaryView>, ProtectedProblem> {
    state
        .sandboxes
        .retire_profile(&caller, &locator(&kind, id)?)
        .await
        .map(Into::into)
        .map(Json)
        .map_err(ProtectedProblem::profile)
}
