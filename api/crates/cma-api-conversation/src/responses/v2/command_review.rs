use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{sandbox::agent_io::MAX_COMMAND_REVIEW_PAGE, AgentId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;
type Auth = Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct V2CommandReview {
    command_id: String,
    response_id: String,
    status: super::controls::shapes::V2CommandState,
    delivery: super::controls::shapes::V2CommandDelivery,
    review_required: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct V2CommandReviewPage {
    object: &'static str,
    agent_id: String,
    data: Vec<V2CommandReview>,
    #[schema(required = true)]
    next_after: Option<String>,
}

#[utoipa::path(get, path = "/api/v2/agents/{agent_id}/command-reviews", tag = "response controls v2",
    params(("agent_id" = String, Path), ("after" = Option<String>, Query, description = "Exclusive decimal admission order"), ("limit" = Option<usize>, Query, description = "Candidate window from 1 through 4")),
    responses((status = 200, body = V2CommandReviewPage), (status = 401, body = serde_json::Value), (status = 403, body = serde_json::Value), (status = 404, body = serde_json::Value), (status = 422, body = serde_json::Value), (status = 503, body = serde_json::Value)))]
// formal: core — Require the original review position and page bound before the authorized candidate read. | replay_rules::review_limit
pub(super) async fn list(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    Path(agent): Path<String>,
    query: Result<Query<ReviewQuery>, QueryRejection>,
) -> Response {
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    let Ok(Query(query)) = query else {
        return invalid();
    };
    let Some(after) = query.after.as_deref().map_or(Some(0), parse_after) else {
        return invalid();
    };
    let Some(limit) = crate::replay_rules::review_limit(query.limit, MAX_COMMAND_REVIEW_PAGE)
    else {
        return invalid();
    };
    match state
        .commands
        .command_reviews(
            &auth.context,
            auth.credential
                .as_ref()
                .map(|credential| credential.value()),
            &AgentId(agent.clone()),
            after,
            limit,
        )
        .await
    {
        Ok(page) => Json(V2CommandReviewPage {
            object: "cma.agent.command_reviews",
            agent_id: agent,
            data: page
                .items
                .into_iter()
                .map(|item| V2CommandReview {
                    command_id: item.command_id.to_string(),
                    response_id: item.response_id.to_string(),
                    status: item.status.into(),
                    delivery: item.delivery.into(),
                    review_required: true,
                })
                .collect(),
            next_after: page.next,
        })
        .into_response(),
        Err(value) => error::admission(value),
    }
}

// formal: core — Read the supplied decimal cursor without truncating it to the signed ledger range. | replay_rules::receipt_after
fn parse_after(value: &str) -> Option<u64> {
    crate::replay_rules::receipt_after(value.as_bytes())
}

// formal: no decision — Return the fixed command review refusal.
fn invalid() -> Response {
    error::field(
        "query",
        "invalid_command_review_page",
        "Supply a positive decimal cursor and a page limit from 1 to 4.",
    )
}
