//! The owner's view of what Guild did under one launch grant.
use super::{launch_grants::GuildLaunchProblem, reads::PageParams, *};
use axum::extract::{rejection::QueryRejection, Path, Query};
use crate::guild_permission_rules::guild_next_cursor_index;
use cma_trigger::guild_shares::{
    launch::{
        GuildLaunchError, GuildLaunchGrantId, GuildLaunchGrantService, GuildLaunchUse,
        GuildLaunchUseId, GuildLaunchUseState,
    },
    GuildShareId,
};
use serde::Serialize;
use utoipa::ToSchema;

const DEFAULT_PAGE: usize = 50;
pub(super) const USES: &str = "/api/v1/guild-shares/{id}/launch-grants/{grant_id}/uses";

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildLaunchUseStateView {
    /// A message waits in the Agent's queue. Nothing has started.
    Admitted,
    /// The message took its own turn, and the grant counted it.
    Started,
    /// The turn it started finished by itself.
    Ended,
    /// The turn it started was interrupted.
    Stopped,
    /// Nothing started and nothing will. `refusal` says why.
    Refused,
}

/// One run Guild asked for under a grant, and what became of it. The task
/// Guild sent is not part of it.
#[derive(Serialize, ToSchema)]
pub(crate) struct GuildLaunchUseView {
    use_id: String,
    grant_id: String,
    /// Guild's own key for the run. One key starts at most one turn.
    use_key: String,
    state: GuildLaunchUseStateView,
    /// A stable code, present exactly when the state is `refused`.
    #[schema(required = true)]
    refusal: Option<String>,
    admitted_at: String,
    /// Null unless a turn started.
    #[schema(required = true)]
    started_at: Option<String>,
    /// Null while the run is still waiting or running.
    #[schema(required = true)]
    settled_at: Option<String>,
}

impl GuildLaunchUseView {
    fn of(grant: &str, row: GuildLaunchUse) -> Self {
        Self {
            use_id: row.use_id.0,
            grant_id: grant.to_owned(),
            use_key: row.use_key,
            state: match row.state {
                GuildLaunchUseState::Admitted => GuildLaunchUseStateView::Admitted,
                GuildLaunchUseState::Started => GuildLaunchUseStateView::Started,
                GuildLaunchUseState::Ended => GuildLaunchUseStateView::Ended,
                GuildLaunchUseState::Stopped => GuildLaunchUseStateView::Stopped,
                GuildLaunchUseState::Refused => GuildLaunchUseStateView::Refused,
            },
            refusal: row.refusal,
            admitted_at: row.admitted_at,
            started_at: row.started_at,
            settled_at: row.settled_at,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GuildLaunchUsePage {
    items: Vec<GuildLaunchUseView>,
    /// Pass as `cursor` to read the next page. Null once a page is not full.
    #[schema(required = true)]
    next: Option<String>,
}

/// List the runs Guild asked for under one launch grant of the caller's
/// share, in use id order. Each carries its own times. A run that has just
/// finished may read as `started` for a few seconds.
// formal: core — Forward the caller, share, grant and cursor, then apply the proved default and next cursor position. | request_rules::page_limit, guild_permission_rules::guild_next_cursor_index
#[utoipa::path(get, path = "/api/v1/guild-shares/{id}/launch-grants/{grant_id}/uses", tag = "guild shares",
    params(("id" = String, Path), ("grant_id" = String, Path),
        ("limit" = Option<usize>, Query, description = "1 to 100; 50 when omitted"),
        ("cursor" = Option<String>, Query, description = "`next` of the previous page")),
    responses((status = 200, body = GuildLaunchUsePage),
        (status = 400, description = "Invalid page request", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share or grant for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn list(
    State(service): State<Arc<GuildLaunchGrantService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((id, grant_id)): Path<(String, String)>,
    query: Result<Query<PageParams>, QueryRejection>,
) -> Result<Json<GuildLaunchUsePage>, GuildLaunchProblem> {
    let Query(query) = query.map_err(|_| {
        GuildLaunchError::Share(GuildShareError::Invalid("invalid launch use page request"))
    })?;
    let limit = crate::page_limit(query.limit, DEFAULT_PAGE);
    let after = query.cursor.map(GuildLaunchUseId);
    let grant = GuildLaunchGrantId(grant_id);
    let uses = service
        .uses(&caller, &GuildShareId(id), &grant, after.as_ref(), limit)
        .await?;
    let next = guild_next_cursor_index(uses.len(), limit)
        .map(|index| uses[index].use_id.0.clone());
    Ok(Json(GuildLaunchUsePage {
        items: uses
            .into_iter()
            .map(|row| GuildLaunchUseView::of(&grant.0, row))
            .collect(),
        next,
    }))
}
