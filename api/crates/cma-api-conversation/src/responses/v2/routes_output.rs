use super::super::{review, stream};
use super::*;
use crate::replay_rules::{indexed_offset, legacy_offset, legacy_output, output_budget, output_cursor, IndexedOffset, OutputCursor};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(in crate::responses::v2) struct OutputQuery {
    after: Option<String>,
}

#[utoipa::path(get, path = "/api/v2/responses/{response_id}/output", tag = "responses v2",
    params(("response_id" = String, Path), ("after" = Option<String>, Query)),
    responses(
        (status = 200, body = Value),
        (status = 404, description = "Response is missing or current access cannot be established (response_not_found)", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Invalid output page cursor (invalid_output_cursor)", body = error::ResponsesV2ErrorEnvelope),
        (status = 503, description = "Caller-wide access checks or an authorized read are temporarily unavailable (response_unavailable)", body = error::ResponsesV2ErrorEnvelope,
            headers(("Retry-After" = u64, description = "Seconds to wait before retrying")))
    ))]
// formal: core — Select the cursor's actual source and limit the authorized page to the original budget. | replay_rules::output_cursor
pub(in crate::responses::v2) async fn output_page(
    State(state): State<ResponsesV2State>,
    auth: Auth,
    opening: Opening,
    Path(id): Path<String>,
    query: Result<Query<OutputQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    let query = match super::super::read_query::output(query) {
        Ok(query) => query,
        Err(error) => return *error,
    };
    let (mut authorization, status) = match authorize(
        &state,
        &auth,
        &AgentResponseId(id.clone()),
        opening.as_deref(),
        None,
        ReadPolicy::Concealed,
    )
    .await
    {
        Ok(value) => value,
        Err(value) => return *value,
    };
    let cursor = output_cursor(query.after.as_deref().map(|value| {
        value.split_once(':').map(|(format, number)| (format, number.parse::<u64>().ok()))
    }));
    if cursor == OutputCursor::Invalid {
        return error::field(
            "after",
            "invalid_output_cursor",
            "Use the returned output-page cursor.",
        );
    }
    if let Err(failure) = review::check(&state, &authorization, &status.receipt).await {
        return stream::http_error(failure);
    }
    let _observation = match state.reads.observe_output_stream(&mut authorization) {
        Ok(value) => value,
        Err(error) => return super::super::error::read(error),
    };
    let receipt = &status.receipt;
    let reading = match state
        .commands
        .response_for_stream(&authorization, &AgentResponseId(id.clone()))
        .await
    {
        Ok(value) if crate::replay_rules::receipt_read(
            receipt.into(), (&value.command.receipt).into(), false,
        ) == crate::replay_rules::ReceiptRead::Continue => value,
        _ => return error::unavailable(),
    };
    let legacy = legacy_offset(&cursor);
    let page=state.reads.with_bound_output_observation(&authorization,reading.command.turn_sequence,reading.output_binding.as_ref(),move |source|Box::pin(async move {
        let offset = indexed_offset(&cursor, source.metadata().index.as_ref());
        let through=source.metadata().through;
        let from = match offset {
            IndexedOffset::Invalid => return Err(layer2_core::sandbox::AgentReadError::InvalidPage),
            IndexedOffset::Empty => return Ok(serde_json::json!({"data":[],"has_more":false,"next_after":null,"through":through})),
            IndexedOffset::Read(from) => from,
        };
        let page=super::super::projection::indexed::output_page(source,from).await?;
        Ok(serde_json::json!({"data":page.items,"has_more":page.more,"next_after":page.more.then(||format!("indexed:{}",page.next)),"through":through}))
    })).await;
    let mut body = match page {
        Ok(Some(value)) => value,
        Ok(None) => {
            let (response, _) =
                match super::super::stream::snapshot(&state, &authorization, receipt).await {
                    Ok(value) => value,
                    Err(error) => return error,
                };
            let Some(from) = legacy else {
                return error::field(
                    "after",
                    "invalid_output_cursor",
                    "The cursor does not match this source format.",
                );
            };
            let Some(span) = legacy_output(from, response.output.len()) else {
                return error::field(
                    "after",
                    "invalid_output_cursor",
                    "The cursor is beyond the output.",
                );
            };
            let next = span.next;
            if !output_budget(
                serde_json::to_vec(&response.output[from..next]).ok().map(|bytes| bytes.len()),
                layer2_core::sandbox::store::indexed::OUTPUT_PAGE_BYTES,
            ) {
                return error::field(
                    "output",
                    "response_output_item_too_large",
                    "One output item exceeds the page budget.",
                );
            }
            serde_json::json!({"data":&response.output[from..next],"has_more":span.more,"next_after":span.more.then(||format!("legacy:{next}"))})
        }
        Err(layer2_core::sandbox::AgentReadError::InvalidPage) => {
            return error::field(
                "after",
                "invalid_output_cursor",
                "Use a cursor from this response and source format.",
            )
        }
        Err(value) => return error::read(value),
    };
    body["object"] = "cma.response.output_page".into();
    body["response_id"] = id.into();
    if let Err(failure) = review::check(&state, &authorization, receipt).await {
        return stream::http_error(failure);
    }
    Json(body).into_response()
}
