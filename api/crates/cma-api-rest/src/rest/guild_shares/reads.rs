use super::*;
use axum::extract::{rejection::QueryRejection, Path, Query};
use crate::guild_permission_rules::guild_next_cursor_index;
use layer2_core::guild_shares::GuildShareId;
use serde::Deserialize;

const DEFAULT_PAGE: usize = 50;

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageParams {
    pub(super) limit: Option<usize>,
    pub(super) cursor: Option<String>,
}

/// List the caller's Guild shares in every state, in share id order.
// formal: core — Use the original caller and cursor, then apply the proved default and exact next cursor position. | request_rules::page_limit, guild_permission_rules::guild_next_cursor_index
#[utoipa::path(get, path = "/api/v1/guild-shares", tag = "guild shares",
    params(("limit" = Option<usize>, Query, description = "1 to 100; 50 when omitted"),
        ("cursor" = Option<String>, Query, description = "`next` of the previous page")),
    responses((status = 200, body = GuildSharePage),
        (status = 400, description = "Invalid page request", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn list(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    query: Result<Query<PageParams>, QueryRejection>,
) -> Result<Json<GuildSharePage>, GuildShareProblem> {
    let Query(query) =
        query.map_err(|_| GuildShareError::Invalid("invalid guild share page request"))?;
    let limit = crate::page_limit(query.limit, DEFAULT_PAGE);
    let after = query.cursor.map(GuildShareId);
    let shares = service.list(&caller, after.as_ref(), limit).await?;
    let next = guild_next_cursor_index(shares.len(), limit)
        .map(|index| shares[index].share_id.0.clone());
    Ok(Json(GuildSharePage {
        items: shares.into_iter().map(GuildShareView::from).collect(),
        next,
    }))
}

/// Read one of the caller's Guild shares.
// formal: no decision — Forward the original caller and share ID and render the service's result.
#[utoipa::path(get, path = "/api/v1/guild-shares/{id}", tag = "guild shares",
    params(("id" = String, Path)),
    responses((status = 200, body = GuildShareView),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn read(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Result<Json<GuildShareView>, GuildShareProblem> {
    Ok(Json(service.get(&caller, &GuildShareId(id)).await?.into()))
}
