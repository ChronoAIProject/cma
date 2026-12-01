//! Owner-only channel configuration discovery.
use super::{
    management_responses::{management_error, parse_channel_id},
    problems::no_store,
};
use crate::{
    auth::Creator,
    channels::{configuration_view, management::ManagementState},
};
use axum::{
    extract::{Path, State},
    response::{IntoResponse, Response},
    Json,
};

#[utoipa::path(
    get,
    path = "/v1/channels/{channel_id}/configuration-view",
    operation_id = "getChannelConfigurationView",
    tag = "channels",
    security(("creatorBearer" = [])),
    params(("channel_id" = String, Path), ("X-CMAEG-Owner" = Option<String>, Header)),
    responses(
        (status = 200, body = configuration_view::ChannelConfigurationView),
        (status = "default", body = cmaeg_core::problem::Problem, content_type = "application/problem+json")
    )
)]
pub async fn read(
    State(state): State<ManagementState>,
    creator: Creator,
    Path(raw_id): Path<String>,
) -> Response {
    let id = match parse_channel_id(&raw_id) {
        Ok(id) => id,
        Err(error) => return management_error(error),
    };
    match configuration_view::read(&state, &creator, &id).await {
        Ok(view) => no_store(Json(view).into_response()),
        Err(error) => management_error(error),
    }
}
