//! Transport selection and projection around the fenced core operation.
use super::{
    cursor,
    error::Error,
    parse, projection,
    shapes::{EventHead, EventPage},
    snapshot, AgentV2State,
};
use crate::AuthenticatedResourceCaller;
use layer2_core::{
    sandbox::{
        AgentBufferedEventRequest, AgentEventStreamAuthorization, AgentReadError, AgentReadService,
        AgentReplayWindow, agent_io::AgentCommandService,
    },
    AgentId,
};

pub(super) async fn page(
    state: &AgentV2State,
    auth: &AuthenticatedResourceCaller,
    id: AgentId,
    raw: Option<String>,
    preferences: projection::Preferences,
) -> Result<(EventPage, super::external_approval::Preference), Error> {
    let (limit, page_cursor) = parse::snapshot(raw)?;
    let authorization = snapshot::authorize(state, auth, &id).await?;
    let approval_preference = super::external_approval::Preference::new(
        preferences.external_approval,
        &state.external_review_origin,
        &authorization,
    );
    let window = state
        .reads
        .buffered_event_window(&authorization, |window, messages| {
            bind_window(&state.reads, &state.commands, &authorization, window, messages)
        }, |header| {
            let identity = cursor::incarnation(header);
            let (through, after) = match page_cursor {
                Some(value) => cursor::parse_page(&value, &identity, header.head)?,
                None => (header.head, 0),
            };
            Ok::<_, Error>(AgentBufferedEventRequest::Page {
                after,
                through,
                limit,
                message_bindings: preferences.message_bindings,
            })
        })
        .await?;
    let identity = cursor::incarnation(&window.header);
    let mut items = projection::items(
        &window,
        &identity,
        preferences.tool_output,
        preferences.retained_output,
        preferences.tool_exit_codes,
    )?;
    approval_preference.project(&mut items)?;
    // A successful forward window is empty only at its frozen upper bound;
    // oversized first entries and incomplete intervals fail in core.
    let delivered = items.last().map_or(window.through, |item| item.sequence);
    let page = EventPage {
        object: "cma.agent.event_page",
        schema_version: 1,
        agent_id: id.to_string(),
        incarnation: identity.clone(),
        through_cursor: cursor::event(&identity, window.through),
        items,
        next_page_cursor: (delivered < window.through)
            .then(|| cursor::page(&identity, window.through, delivered)),
    };
    if serde_json::to_vec(&page).map_err(|_| Error::History)?.len() > projection::MAX_BYTES {
        return Err(Error::History);
    }
    Ok((page, approval_preference))
}

pub(super) async fn head(
    state: &AgentV2State,
    auth: &AuthenticatedResourceCaller,
    id: AgentId,
    raw: Option<String>,
) -> Result<(EventHead, AgentEventStreamAuthorization), Error> {
    parse::head(raw)?;
    let authorization = snapshot::authorize(state, auth, &id).await?;
    let window = state
        .reads
        .buffered_event_window(&authorization, |window, messages| {
            bind_window(&state.reads, &state.commands, &authorization, window, messages)
        }, |_| {
            Ok::<_, Error>(AgentBufferedEventRequest::Head)
        })
        .await?;
    let identity = cursor::incarnation(&window.header);
    let active_turn = if window.header.active_turn.is_some() {
        Some(
            projection::items(&window, &identity, false, false, false)?
                .into_iter()
                .next()
                .ok_or(Error::History)?,
        )
    } else {
        None
    };
    let head = EventHead {
        object: "cma.agent.event_head",
        schema_version: 1,
        agent_id: id.to_string(),
        incarnation: identity.clone(),
        through_cursor: cursor::event(&identity, window.header.head),
        active_turn,
    };
    Ok((head, authorization))
}

pub(super) async fn bind_window(
    reads: &AgentReadService,
    commands: &AgentCommandService,
    authorization: &AgentEventStreamAuthorization,
    window: AgentReplayWindow,
    messages: bool,
) -> Result<AgentReplayWindow, AgentReadError> {
    let window = cma_conversation_service::ReplayBindingReader::new(commands)
        .bind_replay_window_unfenced(authorization, window)
        .await?;
    if messages {
        commands.bind_message_window_unfenced(reads, authorization, window).await
    } else {
        Ok(window)
    }
}
