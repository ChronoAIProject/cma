use super::{error, read_category, ObservationFailures, ResponsesV2State};
use crate::AuthenticatedResourceCaller;
use axum::response::Response;
use layer2_core::{
    ids::AgentResponseId,
    sandbox::{agent_io::CommandStatusView, AgentEventStreamAuthorization},
};

#[derive(Clone, Copy)]
pub(super) enum ReadPolicy {
    Concealed,
    RetainedOutput,
}

pub(super) async fn authorize(
    state: &ResponsesV2State,
    auth: &AuthenticatedResourceCaller,
    id: &AgentResponseId,
    opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    mut failures: Option<&mut ObservationFailures>,
    policy: ReadPolicy,
) -> Result<(AgentEventStreamAuthorization, CommandStatusView), Box<Response>> {
    let credential = auth.credential.as_ref().map(|value| value.value());
    let value = match policy {
        ReadPolicy::Concealed => {
            cma_conversation_service::CommandStatusReader::new(&state.commands)
                .response_read_status(&auth.context, credential, id, opening)
                .await
        }
        ReadPolicy::RetainedOutput => {
            cma_conversation_service::CommandStatusReader::new(&state.commands)
                .response_status(&auth.context, credential, id)
                .await
        }
    }
    .map_err(|value| {
        if let Some(failures) = &mut failures {
            failures.record_open((
                "command_read",
                crate::stream_telemetry::CloseReason::command(&value).label(),
            ));
        }
        Box::new(match policy {
            ReadPolicy::Concealed => error::response_read_status_error(value),
            ReadPolicy::RetainedOutput => error::admission(value),
        })
    })?;
    if let Some(failures) = &mut failures {
        failures.bind(&value.receipt);
    }
    let authorization = state
        .reads
        .authorize_event_stream_with_opening_standing(
            &auth.context,
            credential,
            &value.receipt.agent_id,
            opening,
        )
        .await
        .map_err(|value| {
            if let Some(failures) = failures {
                failures.record_open(("authorization_open", read_category(&value)));
            }
            Box::new(match policy {
                ReadPolicy::Concealed => error::response_read_authorization_error(value),
                ReadPolicy::RetainedOutput => error::read(value),
            })
        })?;
    Ok((authorization, value))
}
