use crate::decimal_cursor::parse_decimal_bytes;
use std::cmp::Ordering;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("replay_rules_spec.rs");

// Rule — Every percent escape has exactly two following ASCII hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == percent_encoding_rule(bytes@)))]
pub fn well_formed_percent_encoding(bytes: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] percent_triplet_at(bytes@, i),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        if bytes.len() - index < 3
            || !bytes[index + 1].is_ascii_hexdigit()
            || !bytes[index + 2].is_ascii_hexdigit()
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!percent_triplet_at(bytes@, index as int)); }
            return false;
        }
        index += 3;
    }
    true
}

/// Resolve an AG-UI query's global cursor against an optional turn-local offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_position(global, turn, local, result)))]
pub fn agui_query_position(
    global: Option<u64>,
    turn: Option<u64>,
    local: Option<u64>,
) -> Option<(u64, Option<u64>)> {
    let Some(turn_id) = turn else {
        return if local.is_none() {
            Some((global.unwrap_or(0), None))
        } else {
            None
        };
    };
    let first = turn_id.checked_sub(1)?;
    let after = match (global, local) {
        (Some(cursor), Some(offset)) if first.checked_add(offset) == Some(cursor) => cursor,
        (Some(_), Some(_)) => return None,
        (Some(cursor), None) if cursor >= first => cursor,
        (Some(_), None) => return None,
        (None, offset) => first.checked_add(offset.unwrap_or(0))?,
    };
    Some((after, turn))
}

/// A reconnect header takes precedence over an already validated query cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_resume(query_after, turn, header, result)))]
pub fn agui_reconnect_position(
    query_after: u64,
    turn: Option<u64>,
    header: Option<u64>,
) -> Option<u64> {
    let Some(after) = header else {
        return Some(query_after);
    };
    if let Some(turn_id) = turn {
        let first = turn_id.checked_sub(1)?;
        if after < first {
            return None;
        }
    }
    Some(after)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CursorRefusal {
    Malformed,
    WrongIncarnation,
    BeyondHead,
}

// Rule — Accept at most 1,024 raw query bytes before decoding any Agent event query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_query_rule(bytes)))]
pub fn event_query_fits(bytes: usize) -> bool {
    bytes <= 1024
}

// Rule — A decoded field must belong to the endpoint and have no earlier occurrence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == query_field_rule(allowed@, seen@, key)))]
pub fn decoded_query_field_valid(allowed: &[&str], seen: &[&str], key: &str) -> bool {
    item_position(allowed, key).is_some() && item_position(seen, key).is_none()
}

// Rule — Only an absent snapshot limit selects the default. A supplied limit must decode and fit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agent_snapshot_default_rule(value)))]
pub fn agent_snapshot_default(value: Option<&str>) -> Option<u16> {
    match value {
        None => Some(100),
        Some(text) => snapshot_limit(parse_decimal_bytes(text.as_bytes())),
    }
}

// Rule — A missing follow flag opens a subscription. An invalid supplied flag refuses the query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agent_follow_default_rule(value)))]
pub fn agent_follow_default(value: Option<&str>) -> Option<bool> {
    match value {
        None => Some(true),
        Some(text) => parse_replay_boolean(text),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct AgentUiTransport {
    pub enabled: bool,
    pub live_fragments: bool,
}

// Rule — New tabs need both routes, the rollout flag and a recorder. Live fragments need only a recorder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_ui_transport_rule(flag, responses, controls, recorder, result)))]
pub fn agent_ui_transport(
    flag: bool,
    responses: bool,
    controls: bool,
    recorder: bool,
) -> AgentUiTransport {
    AgentUiTransport {
        enabled: flag && responses && controls && recorder,
        live_fragments: recorder,
    }
}

// Rule — Replace sub-100 ms polling intervals. Keep the entire supplied duration otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agent_wake_floor_rule(nanos)))]
pub fn agent_wake_floor(nanos: u128) -> Option<u64> {
    if nanos < 100_000_000 {
        Some(100)
    } else {
        None
    }
}

// Rule — A supplied boolean query value is lower-case true or false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == boolean_query_rule(value)))]
pub fn parse_replay_boolean(value: &str) -> Option<bool> {
    if value == "true" {
        return Some(true);
    }
    if value == "false" {
        return Some(false);
    }
    None
}

// Rule — An explicit Agent snapshot limit is a decoded number from 1 through 200.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_limit_rule(decoded, result)))]
pub fn snapshot_limit(decoded: Option<u64>) -> Option<u16> {
    let value = decoded?;
    if value == 0 || value > 200 {
        return None;
    }
    Some(value as u16)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TailHeader<'a> {
    Missing,
    Repeated,
    Invalid,
    Cursor(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TailRefusal {
    Query,
    Cursor,
}

// Rule — Reject invalid follow or duplicate headers first and require both cursor sources to agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tail_query_rule(follow, query, header)))]
pub fn tail_query<'a>(
    follow: Option<bool>,
    query: Option<&'a str>,
    header: TailHeader<'a>,
) -> Result<(Option<&'a str>, bool), TailRefusal> {
    let Some(follow) = follow else {
        return Err(TailRefusal::Query);
    };
    let header = match header {
        TailHeader::Missing => None,
        TailHeader::Repeated => return Err(TailRefusal::Query),
        TailHeader::Invalid => return Err(TailRefusal::Cursor),
        TailHeader::Cursor(text) => Some(text),
    };
    if let (Some(query), Some(header)) = (query, header) {
        if query != header {
            return Err(TailRefusal::Cursor);
        }
    }
    Ok((if query.is_some() { query } else { header }, follow))
}

// Rule — Use a binding principal only for its own caller and selected generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_principal_rule(caller_matches, expected, actual)))]
pub fn matches_binding_principal(caller_matches: bool, expected: Option<u64>, actual: u64) -> bool {
    if !caller_matches {
        return false;
    }
    match expected {
        None => true,
        Some(generation) => generation == actual,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingServiceUnavailable;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSource {
    Retained,
    Delegated,
    Binding,
    Independent,
    IdentityProxy,
    RequestBoundRead,
}

// Rule — Only binding credentials use the binding service and refuse when it is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_service_rule(source, service)))]
pub fn binding_service<S>(
    source: BindingSource,
    service: Option<S>,
) -> Result<Option<S>, BindingServiceUnavailable> {
    if !matches!(source, BindingSource::Binding) {
        return Ok(None);
    }
    match service {
        Some(service) => Ok(Some(service)),
        None => Err(BindingServiceUnavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingCaller<'a> {
    pub subject: &'a str,
    pub authorization: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredBindingOwner<'a> {
    pub subject: &'a str,
    pub authorization: &'a [u8],
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingNotFound;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingResolution<I, R> {
    Resolve(I),
    ResolveThenBind(I, R),
}

// Rule — Resolve the requested conversation only for the matching authority and generation. When present, bind the original event after resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_resolution_rule(caller, owner, expected_generation, id, event, result)))]
pub fn binding_resolution<I, R>(
    caller: BindingCaller<'_>,
    owner: StoredBindingOwner<'_>,
    expected_generation: Option<u64>,
    id: I,
    event: Option<R>,
) -> Result<BindingResolution<I, R>, BindingNotFound> {
    let caller_matches = caller.subject == owner.subject
        && equal_cursor_bytes(caller.authorization, owner.authorization);
    if !matches_binding_principal(caller_matches, expected_generation, owner.generation) {
        return Err(BindingNotFound);
    }
    Ok(match event {
        Some(event) => BindingResolution::ResolveThenBind(id, event),
        None => BindingResolution::Resolve(id),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EventContextCaller<T> {
    Missing,
    Authenticated { caller: T, source: BindingSource },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum EventContextKeyRefusal {
    Unauthenticated,
    BindingRequired,
}

// Rule — Event context uses the original authenticated binding caller and distinguishes other credentials from absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_context_key_rule(caller)))]
pub fn require_event_context_key<T>(
    caller: EventContextCaller<T>,
) -> Result<T, EventContextKeyRefusal> {
    match caller {
        EventContextCaller::Missing => Err(EventContextKeyRefusal::Unauthenticated),
        EventContextCaller::Authenticated {
            caller,
            source,
        } => {
            if matches!(source, BindingSource::Binding) {
                Ok(caller)
            } else {
                Err(EventContextKeyRefusal::BindingRequired)
            }
        }
    }
}

// Rule — Both layers of an Event Gateway event context use schema version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_context_version_rule(envelope, activity)))]
pub fn event_context_versions_match(envelope: u16, activity: Option<u64>) -> bool {
    if envelope != 1 {
        return false;
    }
    activity == Some(1)
}

// Rule — A Responses v1 metadata object contains at most sixteen string pairs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_metadata_count_rule(count)))]
pub fn response_metadata_count_fits(count: usize) -> bool {
    count <= 16
}

// Rule — A string pair may use up to 64 key characters and 512 value characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_metadata_pair_rule(key_chars, value_chars)))]
pub fn response_metadata_pair_fits(key_chars: usize, value_chars: usize) -> bool {
    if key_chars > 64 {
        return false;
    }
    value_chars <= 512
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseOptionRefusal {
    Stream,
    Model,
    Store,
}

// Rule — Responses v1 requires streaming and rejects an invalid model or store option in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_options_rule(stream, model, store)))]
pub fn response_options(
    stream: bool,
    model: bool,
    store: bool,
) -> Result<(), ResponseOptionRefusal> {
    if !stream {
        return Err(ResponseOptionRefusal::Stream);
    }
    if !model {
        return Err(ResponseOptionRefusal::Model);
    }
    if !store {
        return Err(ResponseOptionRefusal::Store);
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreviousResponseRefusal {
    Unsupported,
    ConversationConflict,
}

// Rule — Refuse previous-response continuation, distinguishing requests that name a conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == previous_response_rule(non_null, has_body_conversation, has_path_agent)))]
pub fn previous_response(
    non_null: bool,
    has_body_conversation: bool,
    has_path_agent: bool,
) -> Result<(), PreviousResponseRefusal> {
    if !non_null {
        return Ok(());
    }
    if has_body_conversation || has_path_agent {
        return Err(PreviousResponseRefusal::ConversationConflict);
    }
    Err(PreviousResponseRefusal::Unsupported)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseConversationRefusal {
    Required,
    Invalid,
    AliasMismatch,
}

// Rule — Use the URL identity when the body omits it and refuse malformed or conflicting identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_conversation_rule(body, path)))]
pub fn response_conversation<'a>(
    body: Option<Option<&'a str>>,
    path: Option<&'a str>,
) -> Result<&'a str, ResponseConversationRefusal> {
    match body {
        None => path.ok_or(ResponseConversationRefusal::Required),
        Some(None) => Err(ResponseConversationRefusal::Invalid),
        Some(Some(id)) => match path {
            Some(path_id) if path_id != id => Err(ResponseConversationRefusal::AliasMismatch),
            _ => Ok(id),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct InvalidResponsePredecessor;

// Rule — A supplied predecessor is positive, fits a signed Turn sequence, and excludes an answer context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_predecessor_rule(decoded, has_answer_context)))]
pub fn response_predecessor(
    decoded: Option<Option<u64>>,
    has_answer_context: bool,
) -> Result<Option<u64>, InvalidResponsePredecessor> {
    let Some(decoded) = decoded else {
        return Ok(None);
    };
    let Some(turn) = decoded else {
        return Err(InvalidResponsePredecessor);
    };
    if turn == 0 || turn > i64::MAX as u64 || has_answer_context {
        return Err(InvalidResponsePredecessor);
    }
    Ok(Some(turn))
}

// Rule — A structured Responses v2 input contains one user message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_message_count_rule(count)))]
pub fn response_message_count_fits(count: usize) -> bool {
    count == 1
}

// Rule — Responses v2 creation accepts only the declared request fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_creation_field_rule(field)))]
pub fn response_creation_field_allowed(field: &str) -> bool {
    field == "conversation"
        || field == "previous_response_id"
        || field == "input"
        || field == "stream"
        || field == "metadata"
        || field == "event_context"
        || field == "answer_context"
        || field == "after_turn_sequence"
        || field == "task_acceptance"
        || field == "model"
        || field == "store"
}

// Rule — A required true flag must be present; an optional true flag may also be omitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_flag_rule(decoded, required)))]
pub fn response_true_flag(decoded: Option<Option<bool>>, required: bool) -> bool {
    match decoded {
        Some(value) => value.unwrap_or(false),
        None => !required,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct InvalidResponseModel;

// Rule — Preserve a decoded model and distinguish omission from a malformed supplied value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_model_rule(decoded)))]
pub fn response_model<T>(decoded: Option<Option<T>>) -> Result<Option<T>, InvalidResponseModel> {
    match decoded {
        None => Ok(None),
        Some(None) => Err(InvalidResponseModel),
        Some(Some(model)) => Ok(Some(model)),
    }
}

// Rule — An input message comes from the user and may have only a message type and content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == user_message_rule(role, kind, extra)))]
pub fn user_message_input(role: Option<&str>, kind: Option<Option<&str>>, extra: bool) -> bool {
    if extra || !matches!(role, Some(role) if role == "user") {
        return false;
    }
    match kind {
        None => true,
        Some(Some(kind)) => kind == "message",
        Some(None) => false,
    }
}

// Rule — The single structured content part has the input_text type and no extra fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == input_text_kind_rule(kind, extra)))]
pub fn input_text_kind(kind: Option<&str>, extra: bool) -> bool {
    if extra {
        return false;
    }
    matches!(kind, Some(kind) if kind == "input_text")
}

// Rule — Preserve decoded input text exactly and refuse an empty string.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == responses_input_text_rule(text)))]
pub fn responses_input_text(text: &str) -> bool {
    !text.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ModelRow<'a> {
    SettingsChanged,
    Turn {
        sequence: u64,
        turn_sequence: u64,
        model: Option<&'a str>,
    },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ModelStep<'a> {
    Continue { legacy_known: bool },
    Found(&'a str),
}

// Rule — Retain a stored model name and use the deployment default for a missing or empty name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == model_name_rule(name)))]
pub fn historical_model_name(name: Option<&str>) -> &str {
    if let Some(name) = name {
        if !name.is_empty() {
            return name;
        }
    }
    "deployment-default"
}

// Rule — After a settings change, a matching historical turn needs its own model to have a known name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == historical_model_rule(initial, turn, legacy_known, row)))]
pub fn historical_model_step<'a>(
    initial: Option<&'a str>,
    turn: u64,
    legacy_known: bool,
    row: ModelRow<'a>,
) -> ModelStep<'a> {
    if let ModelRow::Turn {
        sequence,
        turn_sequence,
        model,
    } = row
    {
        if sequence == turn && turn_sequence == turn {
            if model.is_some() {
                return ModelStep::Found(historical_model_name(model));
            }
            if !legacy_known {
                return ModelStep::Found("unknown");
            }
            return ModelStep::Found(historical_model_name(initial));
        }
    }
    ModelStep::Continue {
        legacy_known: legacy_known && !matches!(row, ModelRow::SettingsChanged),
    }
}

// Rule — Use the first matching durable turn and discard legacy model evidence only after settings change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_models_rule(initial, turn, rows@, result)))]
pub fn historical_model_for_turn<'a>(
    initial: Option<&'a str>,
    turn: u64,
    rows: &[ModelRow<'a>],
) -> Option<&'a str> {
    let mut legacy_known = true;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] model_turn_matches(rows@[i], turn),
            legacy_known == legacy_model_known(rows@, index as int),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        match historical_model_step(initial, turn, legacy_known, rows[index]) {
            ModelStep::Continue {
                legacy_known: known,
            } => legacy_known = known,
            ModelStep::Found(model) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! { assert(first_model_turn(rows@, turn, index as int)); }
                return Some(model);
            }
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FragmentRelease {
    Deliver,
    Defer { catch_up: bool },
}

// Rule — Defer a fragment when its runtime generation or active turn changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_release_rule(event_wake, released, current)))]
pub fn decide_fragment_release(
    event_wake: bool,
    released: (Option<u64>, Option<u64>),
    current: (Option<u64>, Option<u64>),
) -> FragmentRelease {
    if released.0 != current.0 || released.1 != current.1 {
        FragmentRelease::Defer {
            catch_up: event_wake,
        }
    } else {
        FragmentRelease::Deliver
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTailRead {
    Read,
    Poll,
    Observe,
}

// Rule — Pending durable catch-up wins over live notifications and timed polling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_tail_read_rule(event_wake, follow, after, head, catchup, result)))]
pub fn agent_tail_read(
    event_wake: bool,
    follow: bool,
    after: u64,
    head: u64,
    catchup: bool,
) -> AgentTailRead {
    if after != head || catchup {
        return AgentTailRead::Read;
    }
    if event_wake && follow {
        return AgentTailRead::Observe;
    }
    AgentTailRead::Poll
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeferredFragmentFacts {
    pub current_owner: bool,
    pub same_agent: bool,
    pub same_turn: bool,
    pub same_generation: bool,
    pub thought: bool,
    pub after: u64,
    pub head: u64,
    pub committed: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeferredFragment {
    Gap,
    CountLoss,
    Keep,
    Drop,
}

// Rule — Report obsolete owner and same-turn runtime loss. Release only fragments for the current turn and durable position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == deferred_fragment_rule(facts)))]
pub fn deferred_fragment(facts: DeferredFragmentFacts) -> DeferredFragment {
    if !facts.current_owner {
        return DeferredFragment::Gap;
    }
    if !facts.same_agent || !facts.same_turn {
        return DeferredFragment::Drop;
    }
    if !facts.same_generation {
        return DeferredFragment::CountLoss;
    }
    if facts.after > facts.head || (!facts.thought && facts.after < facts.committed) {
        return DeferredFragment::Drop;
    }
    DeferredFragment::Keep
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayRetryBudget {
    Available,
    Spent,
}

// Rule — A read can start or deliver a result only strictly before its original deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == replay_read_deadline_rule(position)))]
pub fn replay_read_before_deadline(position: Ordering) -> bool {
    matches!(position, Ordering::Less)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayTimeout {
    ReadDeadline,
    ExpiredGrant,
}

// Rule — A timed-out read reports grant expiry if the grant deadline has also been reached.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_timeout_rule(grant_position, result)))]
pub fn replay_timeout(grant_position: Option<Ordering>) -> ReplayTimeout {
    match grant_position {
        Some(position) if !replay_read_before_deadline(position) => ReplayTimeout::ExpiredGrant,
        _ => ReplayTimeout::ReadDeadline,
    }
}

// Rule — A recoverable replay failure within the original deadline may use the one extra read and spends its budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_retry_rule(budget, before_deadline, recoverable, result)))]
pub fn replay_retry(
    budget: ReplayRetryBudget,
    before_deadline: bool,
    recoverable: bool,
) -> Option<ReplayRetryBudget> {
    if matches!(budget, ReplayRetryBudget::Available) && before_deadline && recoverable {
        Some(ReplayRetryBudget::Spent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayFrame {
    Duplicate,
    Send(u64),
    Gap,
}

// Rule — Send only the expected output coordinate with a successor, skip duplicates, and report a gap before changing the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == replay_frame_rule(expected, sequence)))]
pub fn replay_frame(expected: u64, sequence: u64) -> ReplayFrame {
    if sequence < expected {
        return ReplayFrame::Duplicate;
    }
    if sequence != expected {
        return ReplayFrame::Gap;
    }
    match sequence.checked_add(1) {
        Some(next) => ReplayFrame::Send(next),
        None => ReplayFrame::Gap,
    }
}

// Rule — A supplied starting-after cursor belongs to a response only if its last event is known and reaches that cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_page_cursor_rule(after, last)))]
pub fn response_page_cursor(after: Option<u64>, last: Option<u64>) -> bool {
    match after {
        None => true,
        Some(after) => matches!(last, Some(last) if last >= after),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReleaseCheck {
    Expired,
    Fragment,
    Durable,
}

// Rule — An expired event-wake authorization wins over both frame release paths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_check_rule(event_wake, expired, fragment)))]
pub fn frame_release_check(event_wake: bool, expired: bool, fragment: bool) -> ReleaseCheck {
    if event_wake && expired {
        return ReleaseCheck::Expired;
    }
    if fragment {
        ReleaseCheck::Fragment
    } else {
        ReleaseCheck::Durable
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FragmentCheck {
    Standing,
    CurrentHeader,
    StoredHeader,
}

// Rule — Revalidate the header for a fresh batch or an observation, using the event-wake reader when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == fragment_check_rule(recheck, observing, event_wake)))]
pub fn fragment_release_check(recheck: bool, observing: bool, event_wake: bool) -> FragmentCheck {
    if !recheck && !observing {
        return FragmentCheck::Standing;
    }
    match event_wake {
        true => FragmentCheck::CurrentHeader,
        false => FragmentCheck::StoredHeader,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedReplayCounts {
    pub messages: u64,
    pub nonempty_messages: u64,
    pub text_deltas: u64,
    pub finished_deltas: u64,
    pub open_text_bytes: u32,
    pub tool_starts: u64,
    pub tool_finishes: u64,
}

// Rule — Count durable replay frames within the exact JSON integer range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_event_count_rule(counts, includes_tools, result)))]
pub fn indexed_event_count(counts: &IndexedReplayCounts, includes_tools: bool) -> Option<u64> {
    let open_frames = if counts.open_text_bytes != 0 { 2 } else { 0 };
    let prefix = counts
        .messages
        .checked_mul(5)?
        .checked_add(counts.nonempty_messages)?
        .checked_add(counts.text_deltas)?
        .checked_add(open_frames)?;
    let text_frames = prefix.checked_sub(counts.finished_deltas)?;
    let frames = if includes_tools {
        text_frames
            .checked_add(counts.tool_starts.checked_mul(2)?)?
            .checked_add(counts.tool_finishes.checked_mul(2)?)?
    } else {
        text_frames
    };
    if frames <= 9_007_199_254_740_991 {
        Some(frames)
    } else {
        None
    }
}

// Rule — A stored delta extends the open message at its exact byte offset and advances the delta count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_text_delta_rule(offset, content_bytes, before, after)))]
pub fn indexed_text_delta_matches(
    offset: u32,
    content_bytes: usize,
    before: (u64, u32),
    after: (u64, u32),
) -> bool {
    if after.0 <= before.0 || offset != before.1 {
        return false;
    }
    (offset as usize).checked_add(content_bytes) == Some(after.1 as usize)
}

// Rule — The observed tool must retain both its starting event and its output item ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == tool_position_rule(expected, observed)))]
pub fn indexed_tool_position_matches(expected: (u64, u64), observed: (u64, u64)) -> bool {
    expected.0 == observed.0 && expected.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedTextSource {
    Finalized(u64),
    Open,
}

// Rule — Read a finalized message below the count, or the one open message exactly at the count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == indexed_text_source_rule(ordinal, finalized, open)))]
pub fn indexed_text_source(ordinal: u64, finalized: u64, open: bool) -> Option<IndexedTextSource> {
    match ordinal.cmp(&finalized) {
        std::cmp::Ordering::Less => Some(IndexedTextSource::Finalized(ordinal)),
        std::cmp::Ordering::Equal if open => Some(IndexedTextSource::Open),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FinalText {
    Standalone,
    CloseOpen,
}

// Rule — A final message advances the counters and closes exactly the bytes already open.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_final_text_rule(content_bytes, open_bytes, before, after, result)))]
pub fn indexed_final_text(
    content_bytes: usize,
    open_bytes: u32,
    before: (u64, u64),
    after: (u64, u64),
) -> Option<FinalText> {
    let nonempty_delta = if content_bytes == 0 { 0 } else { 1 };
    if after.0 <= before.0 || after.1.checked_sub(before.1) != Some(nonempty_delta) {
        return None;
    }
    if open_bytes == 0 {
        return Some(FinalText::Standalone);
    }
    if content_bytes == open_bytes as usize {
        return Some(FinalText::CloseOpen);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ApprovalEvent {
    Other,
    Requested,
    Resolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalProjection {
    Keep,
    Refuse,
    ShowInbox,
    ClearInbox,
}

// Rule — External approval events require negotiation and only a reviewer can see the inbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_projection_rule(requested, review, event)))]
pub fn external_approval_projection(
    requested: bool,
    review: bool,
    event: ApprovalEvent,
) -> ApprovalProjection {
    match event {
        ApprovalEvent::Other => ApprovalProjection::Keep,
        ApprovalEvent::Requested if requested => {
            if review {
                ApprovalProjection::ShowInbox
            } else {
                ApprovalProjection::ClearInbox
            }
        }
        ApprovalEvent::Resolved if requested => ApprovalProjection::Keep,
        _ => ApprovalProjection::Refuse,
    }
}

// Rule — A paged Responses replay begins at zero or strictly after the supplied sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_paged_replay_rule(after, result)))]
pub fn initial_paged_replay(after: Option<u64>) -> Option<u64> {
    match after {
        Some(last) => last.checked_add(1),
        None => Some(0),
    }
}

/// Release a stored Launch event only for this Launch and strictly after the previous event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_step_rule(previous, requested, observed, seq)))]
pub fn launch_step(previous: u64, requested: &str, observed: &str, seq: u64) -> Option<u64> {
    if requested != observed || seq <= previous {
        return None;
    }
    Some(seq)
}

// Rule — Every row in the bounded Launch page belongs to the same Launch and advances the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_page_rule(requested, rows@, after, limit)))]
pub fn launch_page_matches(requested: &str, rows: &[(&str, u64)], after: u64, limit: u16) -> bool {
    if rows.len() > usize::from(limit) {
        return false;
    }
    let mut previous = after;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= rows.len() <= limit,
            index == 0 ==> previous == after,
            index > 0 ==> previous == rows@[index as int - 1].1,
            forall|i: int| 0 <= i < index ==> {
                let row = #[trigger] rows@[i];
                row.0@ == requested@ && row.1 > if i == 0 { after } else { rows@[i - 1].1 }
            },
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        let (observed, sequence) = rows[index];
        let Some(next) = launch_step(previous, requested, observed, sequence) else {
            return false;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(observed@ == requested@ && sequence > previous);
            assert forall|i: int| 0 <= i <= index implies {
                let row = #[trigger] rows@[i];
                row.0@ == requested@ && row.1 > if i == 0 { after } else { rows@[i - 1].1 }
            } by {
                if i < index {
                    assert(rows@[i].0@ == requested@);
                } else {
                    assert(i == index);
                }
            }
        }
        previous = next;
        index += 1;
    }
    true
}

// Rule — Resume from Last-Event-ID when supplied, otherwise the query cursor or zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_cursor_source_rule(header, query)))]
pub fn launch_cursor_source(header: Option<u64>, query: Option<u64>) -> u64 {
    match header {
        Some(position) => position,
        None => query.unwrap_or(0),
    }
}

// Rule — An explicit Launch page limit must be positive and fit within the store maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_page_limit_rule(decoded, maximum)))]
pub fn launch_page_limit(decoded: Option<u64>, maximum: u16) -> Option<u16> {
    let value = decoded?;
    if value == 0 || value > u64::from(maximum) {
        return None;
    }
    Some(value as u16)
}

// Rule — Launch replay takes an lch_ identifier with a nonempty ASCII embed-safe suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_id_rule(bytes@)))]
pub fn launch_id_fits(bytes: &[u8]) -> bool {
    if bytes.len() <= 4
        || bytes.len() > 128
        || bytes[0] != b'l'
        || bytes[1] != b'c'
        || bytes[2] != b'h'
        || bytes[3] != b'_'
    {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@.take(4) =~= seq![b'l', b'c', b'h', b'_']); }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            4 <= index <= bytes.len(),
            5 <= bytes.len() <= 128,
            bytes@.take(4) == seq![b'l', b'c', b'h', b'_'],
            forall|i: int| 4 <= i < index ==> launch_id_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
}

/// A cursor's sequence must decode before testing its incarnation or stream head.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == event_cursor_rule(sequence, head, exact_incarnation)
))]
pub fn event_cursor(
    sequence: Option<u64>,
    head: u64,
    exact_incarnation: bool,
) -> Result<u64, CursorRefusal> {
    let Some(sequence) = sequence else {
        return Err(CursorRefusal::Malformed);
    };
    if !exact_incarnation {
        return Err(CursorRefusal::WrongIncarnation);
    }
    if sequence > head {
        return Err(CursorRefusal::BeyondHead);
    }
    Ok(sequence)
}

/// Check decoded coordinates, incarnation, forward progress, then the durable head.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == page_cursor_rule(after, through, head, exact_incarnation)
))]
pub fn page_cursor(
    after: Option<u64>,
    through: Option<u64>,
    head: u64,
    exact_incarnation: bool,
) -> Result<(u64, u64), CursorRefusal> {
    let (Some(after), Some(through)) = (after, through) else {
        return Err(CursorRefusal::Malformed);
    };
    if !exact_incarnation {
        return Err(CursorRefusal::WrongIncarnation);
    }
    if after >= through {
        return Err(CursorRefusal::Malformed);
    }
    if through > head {
        return Err(CursorRefusal::BeyondHead);
    }
    Ok((through, after))
}

// Rule — Bind the incarnation and decimal coordinates to their original slices in an ags1 cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == page_coordinates_rule(bytes@, expected@, head)))]
pub fn parse_page_coordinates(
    bytes: &[u8],
    expected: &[u8],
    head: u64,
) -> Result<(u64, u64), CursorRefusal> {
    let (incarnation, coordinates) = cursor_fields(bytes, true).ok_or(CursorRefusal::Malformed)?;
    let delimiter = coordinate_separator(coordinates).ok_or(CursorRefusal::Malformed)?;
    let (through, rest) = coordinates.split_at(delimiter);
    let (_, after) = rest.split_at(1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let at = delimiter as int;
        assert forall|other: int| #[trigger] coordinate_dot(coordinates@, other) implies at == other by {
            if at < other {
                assert(coordinates@[at] == b'.');
            }
            if other < at {
                assert(coordinates@[other] == b'.');
            }
        }
        assert(after@ =~= coordinates@.skip(delimiter as int + 1));
    }
    let exact_incarnation = equal_cursor_bytes(incarnation, expected);
    page_cursor(
        parse_decimal_bytes(after),
        parse_decimal_bytes(through),
        head,
        exact_incarnation,
    )
}

// Rule — Bind the incarnation and decimal sequence to their original slices in an ag1 cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == event_coordinates_rule(bytes@, expected@, head)))]
pub fn parse_event_coordinates(
    bytes: &[u8],
    expected: &[u8],
    head: u64,
) -> Result<u64, CursorRefusal> {
    let (incarnation, sequence) = cursor_fields(bytes, false).ok_or(CursorRefusal::Malformed)?;
    event_cursor(
        parse_decimal_bytes(sequence),
        head,
        equal_cursor_bytes(incarnation, expected),
    )
}

// Rule — The fixed prefix, incarnation and delimiter determine the two returned wire slices.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_fields_rule(bytes@, page, result)))]
pub fn cursor_fields(bytes: &[u8], page: bool) -> Option<(&[u8], &[u8])> {
    let prefix_len = if page { 5 } else { 4 };
    if bytes.len() < prefix_len + 65 {
        return None;
    }
    let (actual_prefix, rest) = bytes.split_at(prefix_len);
    let prefix_matches = if page {
        let page_prefix = [b'a', b'g', b's', b'1', b'.'];
        equal_cursor_bytes(actual_prefix, &page_prefix)
    } else {
        let event_prefix = [b'a', b'g', b'1', b'.'];
        equal_cursor_bytes(actual_prefix, &event_prefix)
    };
    let (incarnation, rest) = rest.split_at(64);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(incarnation@ =~= bytes@.subrange(prefix_len as int, prefix_len as int + 64));
        assert(rest@[0] == bytes@[prefix_len as int + 64]);
    }
    if !cursor_shape_matches(bytes.len(), prefix_matches, incarnation) || rest[0] != b'.' {
        return None;
    }
    let (_, suffix) = rest.split_at(1);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(suffix@ =~= bytes@.skip(prefix_len as int + 65)); }
    Some((incarnation, suffix))
}

// Rule — Match complete byte slices, including their lengths.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == equal_cursor_bytes_rule(left@, right@)))]
pub fn equal_cursor_bytes(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len() == right.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index
    ))]
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Return the first dot in a page cursor's coordinate suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures coordinate_separator_rule(bytes@, result)))]
pub fn coordinate_separator(bytes: &[u8]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != b'.',
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        if bytes[index] == b'.' {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — A cursor has a known prefix, a canonical incarnation and at most 128 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cursor_shape_rule(bytes, prefix_matches, incarnation@)))]
pub fn cursor_shape_matches(bytes: usize, prefix_matches: bool, incarnation: &[u8]) -> bool {
    if bytes > 128 || !prefix_matches {
        return false;
    }
    valid_incarnation(incarnation)
}

/// Incarnations in both Agent event cursor types are 64 lowercase hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == incarnation_rule(bytes@)))]
pub fn valid_incarnation(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= bytes.len() == 64,
            forall|i: int| 0 <= i < index
                ==> (48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayHeader {
    Missing,
    Multiple,
    Invalid,
    Sequence(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayRefusal {
    Query,
    MultipleHeaders,
    InvalidHeader,
    Disagreement,
}

/// Responses replay requires independently supplied cursors to agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == responses_replay_rule(query, header)))]
pub fn responses_replay_cursor(
    query: Result<Option<u64>, ()>,
    header: ReplayHeader,
) -> Result<Option<u64>, ReplayRefusal> {
    let Ok(query) = query else {
        return Err(ReplayRefusal::Query);
    };
    let header = match header {
        ReplayHeader::Missing => return Ok(query),
        ReplayHeader::Multiple => return Err(ReplayRefusal::MultipleHeaders),
        ReplayHeader::Invalid => return Err(ReplayRefusal::InvalidHeader),
        ReplayHeader::Sequence(cursor) => cursor,
    };
    if let Some(query) = query {
        if query != header {
            return Err(ReplayRefusal::Disagreement);
        }
    }
    Ok(Some(header))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecodedConversation<'a> {
    Text(&'a str),
    Object { fields: usize, id: Option<&'a str> },
    Invalid,
}

// Rule — Preserve the entire supplied string only when it contains a non-whitespace character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_nonblank_rule(text, result)))]
pub fn response_nonblank(text: Option<&str>) -> Option<&str> {
    let Some(text) = text else {
        return None;
    };
    let nonblank = text.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    );
    if nonblank {
        Some(text)
    } else {
        None
    }
}

// Rule — A conversation object has one key, its nonblank string id. A direct string has the same text requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_shape_rule(decoded, result)))]
pub fn conversation_id(decoded: DecodedConversation<'_>) -> Option<&str> {
    let text = match decoded {
        DecodedConversation::Text(text) => Some(text),
        DecodedConversation::Object { fields: 1, id } => id,
        _ => None,
    };
    response_nonblank(text)
}

// Rule — Return the first field outside the Responses create allowlist in object order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_response_field_rule(fields@, result)))]
pub fn first_unsupported_response_field(fields: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= fields.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] response_creation_field_rule(fields@[i]),
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        if !response_creation_field_allowed(fields[index]) {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — The 16-pair limit applies to the entire object and each pair fits both character bounds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_metadata_rule(pairs@, result)))]
pub fn response_metadata_fits(pairs: &[(usize, usize)]) -> bool {
    if !response_metadata_count_fits(pairs.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= pairs.len() <= 16,
            forall|i: int| 0 <= i < index ==> #[trigger] response_metadata_pair_rule(pairs@[i].0, pairs@[i].1),
        decreases pairs.len() - index
    ))]
    while index < pairs.len() {
        let (key_chars, value_chars) = pairs[index];
        if !response_metadata_pair_fits(key_chars, value_chars) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DecodedResponseOptions<'a> {
    pub fields: &'a [&'a str],
    pub has_previous_response: bool,
    pub path_agent: Option<&'a str>,
    pub conversation: Option<DecodedConversation<'a>>,
    pub stream: Option<Option<bool>>,
    pub model: Option<Option<&'a str>>,
    pub store: Option<Option<bool>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ResponseCreateOptions<'a> {
    pub agent: &'a str,
    pub model: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResponseCreateRefusal<'a> {
    Previous(PreviousResponseRefusal),
    Field(&'a str),
    Stream,
    Conversation(ResponseConversationRefusal),
    Model,
    Store,
}

// Rule — Preserve the first response creation refusal and the original selected Agent and model.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_create_plan_rule(options, result)))]
pub fn response_create_plan(
    options: DecodedResponseOptions<'_>,
) -> Result<ResponseCreateOptions<'_>, ResponseCreateRefusal<'_>> {
    if let Err(reason) = previous_response(
        options.has_previous_response,
        options.conversation.is_some(),
        options.path_agent.is_some(),
    ) {
        return Err(ResponseCreateRefusal::Previous(reason));
    }
    if let Some(index) = first_unsupported_response_field(options.fields) {
        return Err(ResponseCreateRefusal::Field(options.fields[index]));
    }
    if !response_true_flag(options.stream, true) {
        return Err(ResponseCreateRefusal::Stream);
    }
    let body = match options.conversation {
        Some(value) => Some(conversation_id(value)),
        None => None,
    };
    let agent = match response_conversation(body, options.path_agent) {
        Ok(agent) => agent,
        Err(reason) => return Err(ResponseCreateRefusal::Conversation(reason)),
    };
    let decoded_model = match options.model {
        Some(model) => Some(response_nonblank(model)),
        None => None,
    };
    let model = match response_model(decoded_model) {
        Ok(model) => model,
        Err(_) => return Err(ResponseCreateRefusal::Model),
    };
    if !response_true_flag(options.store, false) {
        return Err(ResponseCreateRefusal::Store);
    }
    Ok(ResponseCreateOptions { agent, model })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DecodedInputPart<'a> {
    pub fields: usize,
    pub kind: Option<&'a str>,
    pub text: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecodedMessageText<'a> {
    Text(&'a str),
    Parts(&'a [DecodedInputPart<'a>]),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DecodedInputMessage<'a> {
    pub fields: usize,
    pub role: Option<&'a str>,
    pub kind: Option<Option<&'a str>>,
    pub content: DecodedMessageText<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DecodedResponseInput<'a> {
    Text(&'a str),
    Messages {
        count: usize,
        first: Option<DecodedInputMessage<'a>>,
    },
    Invalid,
}

// Rule — Select every textual part in original order, refusing the entire input on any malformed part.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_text_parts_rule(decoded, result)))]
pub fn response_text_parts(decoded: DecodedResponseInput<'_>) -> Option<Vec<&str>> {
    let parts = match decoded {
        DecodedResponseInput::Text(text) => return Some(vec![text]),
        DecodedResponseInput::Messages {
            count,
            first: Some(first),
        } => {
            if !response_message_count_fits(count)
                || !user_message_input(
                    first.role,
                    first.kind,
                    first.fields != if first.kind.is_some() { 3 } else { 2 },
                )
            {
                return None;
            }
            match first.content {
                DecodedMessageText::Text(text) => return Some(vec![text]),
                DecodedMessageText::Parts(parts) => parts,
                DecodedMessageText::Invalid => return None,
            }
        }
        _ => return None,
    };
    let mut texts = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= parts.len(),
            texts.len() == index,
            response_input_parts(decoded) == Some(parts),
            forall|i: int| 0 <= i < index ==> #[trigger] input_part_text(parts@[i]) == Some(texts@[i]),
        decreases parts.len() - index
    ))]
    while index < parts.len() {
        let part = parts[index];
        if !input_text_kind(part.kind, part.fields != 2) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(input_part_text(parts@[index as int]).is_none());
            }
            return None;
        }
        let Some(text) = part.text else {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(input_part_text(parts@[index as int]).is_none());
            }
            return None;
        };
        texts.push(text);
        index += 1;
    }
    Some(texts)
}

// Rule — Only the supported conversation items query fields may reach the reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == items_field_rule(field)))]
pub fn items_field(field: &str) -> bool {
    field == "after" || field == "before" || field == "limit" || field == "order"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemsCursor<'a> {
    Initial,
    After(&'a str),
    Before(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemsQueryError {
    Limit,
    Order,
    BothCursors,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemsQuery<'a> {
    pub limit: usize,
    pub ascending: bool,
    pub cursor: ItemsCursor<'a>,
}

// Rule — Resolve the requested order, limit and exclusive cursor before reading history.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures items_query_rule(limit, order, after, before, result)
))]
pub fn items_query<'a>(
    limit: Option<Option<usize>>,
    order: Option<&str>,
    after: Option<&'a str>,
    before: Option<&'a str>,
) -> Result<ItemsQuery<'a>, ItemsQueryError> {
    let limit = match limit {
        None => 20,
        Some(Some(value)) if (1..=100).contains(&value) => value,
        _ => return Err(ItemsQueryError::Limit),
    };
    let ascending = match order {
        None => false,
        Some(value) if value == "desc" => false,
        Some(value) if value == "asc" => true,
        _ => return Err(ItemsQueryError::Order),
    };
    let cursor = match (after, before) {
        (Some(_), Some(_)) => return Err(ItemsQueryError::BothCursors),
        (Some(id), None) => ItemsCursor::After(id),
        (None, Some(id)) => ItemsCursor::Before(id),
        (None, None) => ItemsCursor::Initial,
    };
    Ok(ItemsQuery {
        limit,
        ascending,
        cursor,
    })
}

// Rule — Use the first occurrence of the requested ID in traversal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures item_position_rule(ids@, id, result), result is Some ==> result->Some_0 < ids.len()))]
pub fn item_position(ids: &[&str], id: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ids.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] ids@[i]@ != id@,
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        if ids[index] == id {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ItemsPage {
    pub start: usize,
    pub count: usize,
    pub has_more: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MissingItemCursor {
    After,
    Before,
}

// Rule — A before page ends at its cursor. Initial and after pages start at their first eligible item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures items_page_rule(ids@, query, result)))]
pub fn items_page(ids: &[&str], query: ItemsQuery<'_>) -> Result<ItemsPage, MissingItemCursor> {
    let (start, available) = match query.cursor {
        ItemsCursor::Initial => (0, ids.len()),
        ItemsCursor::After(id) => {
            let Some(index) = item_position(ids, id) else {
                return Err(MissingItemCursor::After);
            };
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(item_position_rule(ids@, id, Some(index)));
                assert(index < ids.len());
            }
            (index + 1, ids.len() - index - 1)
        }
        ItemsCursor::Before(id) => {
            let Some(index) = item_position(ids, id) else {
                return Err(MissingItemCursor::Before);
            };
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(item_position_rule(ids@, id, Some(index)));
            }
            (index.saturating_sub(query.limit), index)
        }
    };
    Ok(ItemsPage {
        start,
        count: available.min(query.limit),
        has_more: available > query.limit,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveKind {
    Message,
    Thought,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveHeader<'a> {
    pub agent: &'a str,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
    pub head: u64,
    pub committed: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveSource<'a> {
    pub agent: &'a str,
    pub generation: u64,
    pub turn: u64,
    pub after: u64,
    pub kind: LiveKind,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveDisposition {
    Ignore,
    Hold,
    Queue,
    Gap,
}

// Rule — Ignore another Agent, hold future input, and release only a current authorized fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_disposition_rule(header, source, wake, result)))]
pub fn live_disposition(
    header: LiveHeader<'_>,
    source: LiveSource<'_>,
    wake: bool,
) -> LiveDisposition {
    if source.agent != header.agent {
        return LiveDisposition::Ignore;
    }
    if source.after > header.head {
        return LiveDisposition::Hold;
    }
    if header.turn != Some(source.turn) {
        return LiveDisposition::Ignore;
    }
    if header.generation != Some(source.generation) {
        return if wake {
            LiveDisposition::Gap
        } else {
            LiveDisposition::Ignore
        };
    }
    if current_live(header, source) {
        LiveDisposition::Queue
    } else {
        LiveDisposition::Ignore
    }
}

// Rule — Match the stored and observed identities, then apply the committed-message fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == current_live_rule(header, source)))]
pub fn current_live(header: LiveHeader<'_>, source: LiveSource<'_>) -> bool {
    header.agent == source.agent
        && header.generation == Some(source.generation)
        && header.turn == Some(source.turn)
        && (matches!(source.kind, LiveKind::Thought) || source.after >= header.committed)
}

// Rule — An obsolete owner produces a gap, a changed generation counts as loss,
/// and an obsolete turn or position is dropped.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == deferred_live_rule(header, source, owner_current)))]
pub fn deferred_live(
    header: LiveHeader<'_>,
    source: LiveSource<'_>,
    owner_current: bool,
) -> DeferredFragment {
    deferred_fragment(DeferredFragmentFacts {
        current_owner: owner_current,
        same_agent: source.agent == header.agent,
        same_turn: Some(source.turn) == header.turn,
        same_generation: Some(source.generation) == header.generation,
        thought: matches!(source.kind, LiveKind::Thought),
        after: source.after,
        head: header.head,
        committed: header.committed,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StreamOwner<'a> {
    pub agent: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
    pub protocol: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StreamHead<'a> {
    pub agent: &'a str,
    pub created: &'a str,
    pub generation: Option<u64>,
    pub turn: Option<u64>,
    pub head: u64,
}

// Rule — An attachment needs the original Agent and the exact owner instance, epoch and protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stream_owner_rule(previous, current)))]
pub fn stream_owner_matches(previous: StreamOwner<'_>, current: StreamOwner<'_>) -> bool {
    previous.agent == current.agent
        && previous.instance == current.instance
        && previous.epoch == current.epoch
        && previous.protocol == current.protocol
}

// Rule — Compare the original authorized stream head including creation identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stream_head_rule(previous, current)))]
pub fn stream_head_matches(previous: StreamHead<'_>, current: StreamHead<'_>) -> bool {
    previous.agent == current.agent
        && previous.created == current.created
        && previous.generation == current.generation
        && previous.turn == current.turn
        && previous.head == current.head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReattachFacts<'a> {
    pub after: u64,
    pub current: StreamHead<'a>,
    pub drained: Option<(StreamOwner<'a>, StreamHead<'a>)>,
    pub interrupted: StreamOwner<'a>,
    pub held: bool,
    pub deferred: usize,
    pub discarded: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReattachStep {
    Expired,
    Ineligible,
    Subscribe,
}

// Rule — The original deadline wins. Only a drained, idle stream with its same owner may subscribe.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reattach_rule(facts, time, result)))]
pub fn reattach_step(facts: ReattachFacts<'_>, time: std::cmp::Ordering) -> ReattachStep {
    if !matches!(time, std::cmp::Ordering::Less) {
        return ReattachStep::Expired;
    }
    let Some((owner, baseline)) = facts.drained else {
        return ReattachStep::Ineligible;
    };
    if facts.after == facts.current.head
        && facts.current.generation.is_some()
        && facts.current.turn.is_none()
        && stream_owner_matches(owner, facts.interrupted)
        && stream_head_matches(baseline, facts.current)
        && !facts.held
        && facts.deferred == 0
        && facts.discarded == 0
    {
        ReattachStep::Subscribe
    } else {
        ReattachStep::Ineligible
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LiveInterruption {
    CatchUp,
    Reattach,
}

// Rule — Flush a batch that already saw live input before reporting its interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_interruption_rule(had_input)))]
pub fn live_interruption(had_input: bool) -> LiveInterruption {
    if had_input {
        LiveInterruption::CatchUp
    } else {
        LiveInterruption::Reattach
    }
}

// Rule — Keep the original baseline for a previously drained owner, and require the current attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == drained_owner_rule(original, previous, bound)))]
pub fn capture_drained_owner(
    original: StreamOwner<'_>,
    previous: Option<StreamOwner<'_>>,
    bound: Option<StreamOwner<'_>>,
) -> bool {
    if let Some(previous) = previous {
        if stream_owner_matches(previous, original) {
            return false;
        }
    }
    match bound {
        None => false,
        Some(bound) => stream_owner_matches(bound, original),
    }
}

// Rule — The durable head must be delivered before handling a live tail or reporting a gap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_tail_rule(follow, after, head)))]
pub fn live_tail_ready(follow: bool, after: u64, head: u64) -> bool {
    follow && after == head
}

// Rule — A queued gap or ready live fragment forces an immediate refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == wait_for_live_rule(gap, losses, deferred, held, head)))]
pub fn wait_for_live(
    gap: bool,
    losses: u64,
    deferred: usize,
    held: Option<u64>,
    head: u64,
) -> bool {
    !gap && losses == 0
        && deferred == 0
        && match held {
            None => true,
            Some(after) => after > head,
        }
}

// Rule — Re-read whenever the authorized header has changed or durable records are outstanding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == refresh_tail_rule(previous, observed, after)))]
pub fn refresh_tail_required(
    previous: StreamHead<'_>,
    observed: StreamHead<'_>,
    after: u64,
) -> bool {
    !stream_head_matches(previous, observed) || after < observed.head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StreamOpening {
    pub live: bool,
    pub heads: bool,
    pub wake: bool,
    pub bounded: bool,
    pub gap: bool,
}

// Rule — A bounded read never subscribes. A following read observes live input and requests a head wake when enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stream_opening_rule(follow, event_wake, observing, result)))]
pub fn stream_opening(follow: bool, event_wake: bool, observing: bool) -> StreamOpening {
    let wake = event_wake || observing;
    StreamOpening {
        live: follow,
        heads: follow && wake,
        wake,
        bounded: !follow,
        gap: follow,
    }
}

// Rule — A bounded read ends at the original authorized head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stream_bound_rule(bounded, head)))]
pub fn stream_read_bound(bounded: bool, head: u64) -> Option<u64> {
    if bounded {
        Some(head)
    } else {
        None
    }
}

// Rule — Keep a read open until it has reached the bounded end, unless this is a follow stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stream_end_rule(follow, after, through)))]
pub fn stream_ended(follow: bool, after: u64, through: u64) -> bool {
    after >= through && !follow
}

// Rule — An oversized projected event is refused before it can advance the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == stream_payload_rule(bytes, maximum)))]
pub fn stream_payload_fits(bytes: usize, maximum: usize) -> bool {
    bytes <= maximum
}

// Rule — Preserve the queued validation obligation or start one for a new nonempty live batch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == live_batch_rule(required, count)))]
pub fn live_batch_validation(required: bool, count: usize) -> bool {
    required || count > 0
}

// Rule — Only a successful standing or header read may release the original frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == release_authorized_rule(read)))]
pub fn release_authorized<E>(read: Option<Result<(), E>>) -> bool {
    matches!(read, Some(Ok(())))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DiscoveryStep {
    Stop,
    Skip,
    Attach,
}

// Rule — Stop at the first other sequence and attach only to RUN_ERROR on the current suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_step_rule(sequence, row, kind, result)))]
pub fn discovery_step(sequence: u64, row: Option<u64>, kind: &str) -> DiscoveryStep {
    if row != Some(sequence) {
        DiscoveryStep::Stop
    } else if kind == "RUN_ERROR" {
        DiscoveryStep::Attach
    } else {
        DiscoveryStep::Skip
    }
}

// Rule — Only a current, unfinished run can interrupt with the pending approval state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == current_run_rule(ended, run, current)))]
pub fn current_run(ended: bool, run: Option<u64>, current: Option<u64>) -> bool {
    !ended && run.is_some() && run == current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayQueueStep {
    Wait,
    ContinueText,
    Read,
    Empty,
}

// Rule — Shared replay first drains the pending response, then a partial message and then the next source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_queue_step_rule(observing, pending, text, sources, result)))]
pub fn replay_queue_step(
    observing: bool, pending: usize, text: bool, sources: usize,
) -> ReplayQueueStep {
    if !observing || pending != 0 {
        ReplayQueueStep::Wait
    } else if text {
        ReplayQueueStep::ContinueText
    } else if sources > 0 {
        ReplayQueueStep::Read
    } else {
        ReplayQueueStep::Empty
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiFragment {
    Ignore,
    Hold,
    Publish,
}

// Rule — Reject obsolete AG-UI fragments before testing the durable head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_fragment_rule(header, source, result)))]
pub fn agui_fragment(header: LiveHeader<'_>, source: LiveSource<'_>) -> AguiFragment {
    if !current_live(header, source) {
        AguiFragment::Ignore
    } else if source.after > header.head {
        AguiFragment::Hold
    } else {
        AguiFragment::Publish
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiRow {
    Skip,
    End,
    Project(u64),
}

// Rule — A previously seen row cannot re-enter the stream. A different requested turn ends the replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_row_rule(after, sequence, run, turn, started, result)))]
pub fn agui_row(after: u64, sequence: u64, run: Option<u64>, turn: u64, started: Option<u64>) -> AguiRow {
    if sequence <= after {
        return AguiRow::Skip;
    }
    if let Some(next) = started {
        if let Some(run) = run {
            if run != next {
                return AguiRow::End;
            }
        }
        AguiRow::Project(next)
    } else {
        AguiRow::Project(turn)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TextStep {
    Start,
    Delta { end: usize, complete: bool },
    Finish,
}

// Rule — Emit the start, then the longest complete-character prefix of at most 8192 bytes, then the end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures text_step_rule(stage, bytes@, offset, result)))]
pub fn text_step(stage: u8, bytes: &[u8], offset: usize) -> TextStep {
    if stage == 0 {
        return TextStep::Start;
    }
    if stage != 1 || offset > bytes.len() {
        return TextStep::Finish;
    }
    let bound = offset.saturating_add(8192).min(bytes.len());
    let mut end = bound;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            offset <= end <= bound <= bytes.len(),
            forall|i: int| end < i <= bound ==> !text_boundary(bytes@, i),
        decreases end - offset
    ))]
    while end > offset && end < bytes.len() && (128..192).contains(&bytes[end]) {
        end -= 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if end < bytes.len() && end < offset + 8192 {
            assert(end < bound);
            assert(!text_boundary(bytes@, bound as int));
            assert(bound < bytes.len());
            assert(bound == offset + 8192);
        }
    }
    TextStep::Delta { end, complete: end == bytes.len() }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiOpening {
    Owner,
    Resource,
    OwnerRun(u64),
    ResourceRun(u64),
}

// Rule — A requested turn always uses the bounded replay, preserving the caller's authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_opening_rule(resource, turn, result)))]
pub fn agui_opening(resource: bool, turn: Option<u64>) -> AguiOpening {
    match (turn, resource) {
        (Some(turn), true) => AguiOpening::ResourceRun(turn),
        (Some(turn), false) => AguiOpening::OwnerRun(turn),
        (None, true) => AguiOpening::Resource,
        (None, false) => AguiOpening::Owner,
    }
}

// Rule — A reconnect accepts only one canonical decimal header, after validating the original query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_header_rule(position, first, second, result)))]
pub fn agui_header(
    position: Option<(u64, Option<u64>)>,
    first: Option<&[u8]>,
    second: Option<&[u8]>,
) -> Option<(u64, Option<u64>)> {
    if second.is_some() {
        return None;
    }
    let (after, turn) = position?;
    let header = match first {
        Some(bytes) => Some(parse_decimal_bytes(bytes)?),
        None => None,
    };
    Some((agui_reconnect_position(after, turn, header)?, turn))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiFailure {
    UnknownRun,
    InvalidPage,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiRefusal {
    TurnNotFound,
    Unavailable,
    BeyondHead(u64),
    Read,
}

// Rule — Differentiate a missing resumed turn, an unavailable submitted run and a cursor beyond the observed head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_refusal_rule(error, resume, after, head, result)))]
pub fn agui_refusal(error: AguiFailure, resume: bool, after: u64, head: Option<u64>) -> AguiRefusal {
    match error {
        AguiFailure::UnknownRun => {
            if resume { AguiRefusal::TurnNotFound } else { AguiRefusal::Unavailable }
        }
        AguiFailure::InvalidPage => match head {
            Some(head) if after > head => AguiRefusal::BeyondHead(head),
            _ => AguiRefusal::Read,
        },
        AguiFailure::Other => AguiRefusal::Read,
    }
}

// Rule — A shared replay may queue only the observed rows strictly past the original cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_source_rule(after, sequence)))]
pub fn agui_source(after: u64, sequence: u64) -> bool {
    sequence > after
}

// Rule — A run stops on the first terminal event; an unscoped stream continues.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_close_rule(run, terminal)))]
pub fn agui_close(run: Option<u64>, terminal: bool) -> bool {
    run.is_some() && terminal
}

// Rule — A shared projection must fit both the frame count and the serialized byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_budget_rule(frames, bytes)))]
pub fn agui_budget(frames: usize, bytes: usize) -> bool {
    frames <= 200 && bytes <= 4 * 1024 * 1024
}

// Rule — Finish a bounded replay only after all partial text and buffered rows have drained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_drain_rule(sources, text, through, after)))]
pub fn agui_drain(sources: usize, text: bool, through: Option<u64>, after: u64) -> bool {
    sources == 0 && !text && match through {
        Some(limit) => after >= limit,
        None => false,
    }
}

// Rule — Mark only the last frame with the exact interruption cursor as superseded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_interrupt_rule(after, sequence)))]
pub fn agui_interrupt(after: u64, sequence: Option<u64>) -> bool {
    sequence == Some(after)
}

// Rule — Do not read a live notification after the run has ended or on a bounded read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_live_rule(ended, follow)))]
pub fn agui_live(ended: bool, follow: bool) -> bool {
    follow && !ended
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiTextRole {
    User,
    Assistant,
    Other,
}

// Rule — Use the user and assistant roles only for the matching message tags.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_text_role_rule(kind, result)))]
pub fn agui_text_role(kind: AguiTextRole) -> Option<&'static str> {
    match kind {
        AguiTextRole::User => Some("user"),
        AguiTextRole::Assistant => Some("assistant"),
        AguiTextRole::Other => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiPath {
    Legacy,
    Bounded,
    Submitted(u64),
}

// Rule — Preserve the legacy wire path or open precisely the submitted bounded run.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_path_rule(enabled, run, result)))]
pub fn agui_path(enabled: bool, run: Option<u64>) -> AguiPath {
    match (enabled, run) {
        (false, _) => AguiPath::Legacy,
        (true, None) => AguiPath::Bounded,
        (true, Some(sequence)) => AguiPath::Submitted(sequence),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiGrant {
    Reuse,
    Request,
    Owner,
}

// Rule — Reuse only a grant returned by the read service for this request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_grant_rule(resource, matched, result)))]
pub fn agui_grant<T>(resource: bool, matched: Option<&T>) -> AguiGrant {
    if matched.is_some() {
        AguiGrant::Reuse
    } else if resource {
        AguiGrant::Request
    } else {
        AguiGrant::Owner
    }
}

// Rule — A replay follows by default, and an explicit false selects a durable read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_follow_rule(requested)))]
pub fn agui_follow(requested: Option<bool>) -> bool {
    requested.unwrap_or(true)
}

// Rule — Decide from the original requested turn and the newly observed start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_turn_rule(run, turn, started, result)))]
pub fn agui_turn(run: Option<u64>, turn: u64, started: Option<u64>) -> Option<u64> {
    match (started, run) {
        (Some(next), Some(requested)) if requested != next => None,
        (Some(next), _) => Some(next),
        (None, _) => Some(turn),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiRefresh {
    Lost,
    CatchUp,
    Current,
}

// Rule — Refuse a replaced incarnation or a shrinking durable head before selecting a refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_refresh_rule(previous, current, after, result)))]
pub fn agui_refresh(previous: Option<StreamHead<'_>>, current: StreamHead<'_>, after: u64) -> AguiRefresh {
    let Some(previous) = previous else {
        return AguiRefresh::CatchUp;
    };
    if previous.created != current.created || current.head < previous.head {
        AguiRefresh::Lost
    } else if !stream_head_matches(previous, current) || after < current.head {
        AguiRefresh::CatchUp
    } else {
        AguiRefresh::Current
    }
}

// Rule — Only a non-following read without a shared observer uses the durable page scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_page_scope_rule(follow, observing)))]
pub fn agui_page_scope(follow: bool, observing: bool) -> bool {
    !follow && !observing
}

// Rule — A stream page may be delivered only from the original incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_incarnation_rule(previous, actual)))]
pub fn agui_incarnation(previous: Option<&str>, actual: &str) -> bool {
    match previous {
        Some(value) => actual == value,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiInitialRead {
    BeyondHead,
    MissingRun,
    Seek { prefix: u64, through: Option<u64> },
}

// Rule — Validate the cursor first and then the requested run against the same authorized head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_initial_read_rule(after, run, head, follow, result)))]
pub fn agui_initial_read(after: u64, run: Option<u64>, head: u64, follow: bool) -> AguiInitialRead {
    if after > head {
        return AguiInitialRead::BeyondHead;
    }
    let prefix = match run {
        Some(turn) if turn == 0 || turn > head => return AguiInitialRead::MissingRun,
        Some(turn) => after.max(turn - 1),
        None => after,
    };
    AguiInitialRead::Seek { prefix, through: if follow { None } else { Some(head) } }
}

// Rule — A turn begins at the exact durable sequence supplied by its own start record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_turn_start_rule(run, sequence, started)))]
pub fn agui_turn_start(run: Option<u64>, sequence: u64, started: Option<u64>) -> bool {
    run == Some(sequence) && started == Some(sequence)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiResume {
    Unknown,
    InvalidPage,
    Terminal,
    Pending,
    Submitted,
    Continue,
}

// Rule — A completed or interrupted run cannot resume beyond its own last durable event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_resume_turn_rule(turn, after, found, resume, terminal, head, active, approvals, result)))]
pub fn agui_resume_turn(
    turn: u64, after: u64, found: bool, resume: bool, terminal: Option<u64>,
    head: Option<u64>, active: Option<u64>, approvals: usize,
) -> AguiResume {
    if after >= turn && !found {
        return AguiResume::Unknown;
    }
    if resume {
        if let Some(last) = terminal {
            if after > last {
                return AguiResume::InvalidPage;
            }
            if after == last {
                return AguiResume::Terminal;
            }
        }
        if head == Some(after) && active == Some(turn) && approvals > 0 {
            return AguiResume::Pending;
        }
    } else if after >= turn {
        return AguiResume::Submitted;
    }
    AguiResume::Continue
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiValidation {
    CustodyEnded,
    Expired,
    Fresh,
    Cached,
}

// Rule — Check custody, then expiry, before selecting a fresh or cached authorization read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_validation_rule(observation, grant, expiry, follow, result)))]
pub fn agui_validation(
    observation: Option<bool>, grant: Option<bool>, expiry: Option<u128>, follow: bool,
) -> AguiValidation {
    if observation == Some(false) {
        AguiValidation::CustodyEnded
    } else if grant.is_some() && expiry == Some(0u128) {
        AguiValidation::Expired
    } else if grant.is_some() && (!follow || observation.is_some() || grant == Some(false)) {
        AguiValidation::Fresh
    } else {
        AguiValidation::Cached
    }
}

// Rule — The previous observation expires at the one-second boundary, including equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_cache_rule(force, age, observed)))]
pub fn agui_cache(force: bool, age: u128, observed: bool) -> bool {
    !force && age < 1_000_000_000 && observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiEnd {
    Completed(u64),
    Failed(u64),
    Interrupted(u64),
    Stopped,
    Deleted,
    Other,
}

// Rule — A terminal record belongs to the selected turn, except for a whole-Agent stop or deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_terminal_rule(run, turn, found, prior, record)))]
pub fn agui_terminal(
    run: Option<u64>, turn: u64, found: bool, prior: Option<u64>, record: AguiEnd,
) -> bool {
    if !found || prior.is_some() || run != Some(turn) {
        return false;
    }
    match record {
        AguiEnd::Completed(seq) | AguiEnd::Failed(seq) | AguiEnd::Interrupted(seq) => seq == turn,
        AguiEnd::Stopped | AguiEnd::Deleted => true,
        AguiEnd::Other => false,
    }
}

// Rule — Check the exact requested turn once the durable seek has reached it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_missing_rule(run, after, cursor, found)))]
pub fn agui_missing(run: Option<u64>, after: u64, cursor: u64, found: bool) -> bool {
    match run {
        Some(turn) => after < turn && turn <= cursor && !found,
        None => false,
    }
}

// Rule — An authorized old reader can resume a submitted run only at its own original turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_submit_rule(run, after)))]
pub fn agui_submit(run: Option<u64>, after: u64) -> bool {
    match run {
        Some(turn) => after >= turn,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AguiRelease {
    Deliver,
    LoseBatch,
    Suppress,
}

// Rule — Discard an obsolete live batch before deciding whether a private thought may be released.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_release_rule(live, original, current, kind, owner, result)))]
pub fn agui_release(
    live: bool, original: Option<StreamHead<'_>>, current: Option<StreamHead<'_>>,
    kind: &str, owner: bool,
) -> AguiRelease {
    if live {
        let same = match (original, current) {
            (Some(previous), Some(current)) => stream_head_matches(previous, current),
            (None, None) => true,
            _ => false,
        };
        if !same {
            return AguiRelease::LoseBatch;
        }
    }
    if kind == "REASONING_MESSAGE_CONTENT" && !owner {
        AguiRelease::Suppress
    } else {
        AguiRelease::Deliver
    }
}

// Rule — The pending approval must belong to an unfinished active run of a waiting Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == agui_waiting_rule(ended, run, active, waiting)))]
pub fn agui_waiting(ended: bool, run: Option<u64>, active: Option<u64>, waiting: bool) -> bool {
    waiting && current_run(ended, run, active)
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchStanding {
    Admit,
    Erasing,
    Unavailable,
}

// Rule — A successful account check admitting the current owner precedes every page and emission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_standing_rule(status, result)))]
pub fn launch_standing(status: Option<bool>) -> LaunchStanding {
    match status {
        Some(false) => LaunchStanding::Admit,
        Some(true) => LaunchStanding::Erasing,
        None => LaunchStanding::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchPoll {
    Stop,
    Deliver,
    Read,
    Wait,
}

// Rule — Deliver buffered rows first. A finite replay stops at exhaustion and a live full page polls immediately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_poll_rule(buffered, follow, previous, limit, result)))]
pub fn launch_poll(buffered: usize, follow: bool, previous: usize, limit: u16) -> LaunchPoll {
    if buffered != 0 {
        LaunchPoll::Deliver
    } else if !follow {
        LaunchPoll::Stop
    } else if previous == usize::from(limit) {
        LaunchPoll::Read
    } else {
        LaunchPoll::Wait
    }
}

// Rule — Both initial and refreshed cursors must be at or below the current Launch head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_head_rule(after, head)))]
pub fn launch_head(after: u64, head: u64) -> bool {
    after <= head
}

// Rule — Omitted page size uses the store default. A stream follows unless explicitly disabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == launch_options_rule(limit, follow, default_limit)))]
pub fn launch_options(limit: Option<u16>, follow: Option<bool>, default_limit: u16) -> (u16, bool) {
    (limit.unwrap_or(default_limit), follow.unwrap_or(true))
}

// Rule — An absent event header preserves the query. A repeated or malformed header refuses the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_header_rule(first, second, result)))]
pub fn launch_header(first: Option<&[u8]>, second: Option<&[u8]>) -> Result<Option<u64>, ()> {
    if second.is_some() {
        return Err(());
    }
    match first {
        None => Ok(None),
        Some(bytes) => match parse_decimal_bytes(bytes) {
            Some(position) => Ok(Some(position)),
            None => Err(()),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchProblem {
    Erasing,
    Missing,
    Invalid,
    BeyondHead(u64),
    Unavailable,
}

// Rule — Only a cursor beyond the durable head may include that head in the refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_problem_rule(problem, result)))]
pub fn launch_problem(problem: LaunchProblem) -> (u16, Option<u64>) {
    match problem {
        LaunchProblem::Erasing => (403, None),
        LaunchProblem::Missing => (404, None),
        LaunchProblem::Invalid => (400, None),
        LaunchProblem::BeyondHead(head) => (400, Some(head)),
        LaunchProblem::Unavailable => (503, None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CompanionSandboxStatus {
    Provisioning,
    Active,
    Pausing,
    Paused,
    Reviving,
    Rotating,
    Retiring,
    Failed,
    Retired,
}

// Rule — Only the paused and pausing states advertise a pause on the authorized lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == companion_paused_rule(status)))]
pub fn companion_paused(status: CompanionSandboxStatus) -> bool {
    matches!(status, CompanionSandboxStatus::Pausing | CompanionSandboxStatus::Paused)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalOrigin<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub path: &'a str,
}

// Rule — Admit only an HTTPS origin without any credentials, extra path, query or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_url_rule(url)))]
pub fn approval_url(url: ApprovalOrigin<'_>) -> bool {
    url.scheme == "https" && url.host.is_some() && url.username.is_empty()
        && url.password.is_none() && url.query.is_none() && url.fragment.is_none()
        && url.path == "/"
}

// Rule — A raw review origin may not contain a backslash, a control or a Unicode whitespace scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_character_rule(value)))]
pub fn approval_character(value: char) -> bool {
    let code = value as u32;
    !(code <= 0x20 || (0x7f..=0xa0).contains(&code)
        || (0x2000..=0x200a).contains(&code)
        || matches!(code, 0x5c | 0x1680 | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalHeader {
    Absent,
    Observe,
    Review,
}

// Rule — A caller may advertise review only with a configured origin and current review authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_header_rule(requested, authorized, origin, result)))]
pub fn approval_header(requested: bool, authorized: bool, origin: Option<&str>) -> ApprovalHeader {
    if !requested {
        ApprovalHeader::Absent
    } else if authorized && origin.is_some() {
        ApprovalHeader::Review
    } else {
        ApprovalHeader::Observe
    }
}

// Rule — Only a negotiated request can display a configured and authorized inbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_inbox_rule(requested, authorized, origin, event, result)))]
pub fn approval_inbox(
    requested: bool, authorized: bool, origin: Option<&str>, event: ApprovalEvent,
) -> ApprovalProjection {
    let review = authorized && origin.is_some();
    external_approval_projection(requested, review, event)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalBinding {
    Empty,
    Command,
    Message,
}

// Rule — A nonempty window binds command evidence before any optional message evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_binding_rule(rows, requested, result)))]
pub fn approval_binding(rows: usize, requested: bool) -> ApprovalBinding {
    if rows == 0 {
        ApprovalBinding::Empty
    } else if requested {
        ApprovalBinding::Message
    } else {
        ApprovalBinding::Command
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalPayload {
    Report,
    Stop,
    Reject,
}

// Rule — A projected item costs its serialized bytes and one separator within the four MiB page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_payload_rule(used, item, rows, maximum, result)))]
pub fn approval_payload(used: usize, item: usize, rows: usize, maximum: usize) -> ApprovalPayload {
    if used < maximum && item < maximum - used {
        ApprovalPayload::Report
    } else if rows == 0 {
        ApprovalPayload::Reject
    } else {
        ApprovalPayload::Stop
    }
}

// Rule — A forward snapshot page continues exactly when the last returned row is below its frozen head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_next_rule(after, through, last)))]
pub fn approval_next(after: Option<u64>, through: u64, last: Option<u64>) -> Option<u64> {
    let delivered = last.unwrap_or(after.unwrap_or(through));
    if delivered < through { Some(delivered) } else { None }
}

// Rule — Preserve the requested Agent identity and exact captured incarnation across the head window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_identity_rule(agent, captured, observed_agent, observed)))]
pub fn approval_identity(agent: &str, captured: &str, observed_agent: &str, observed: &str) -> bool {
    agent == observed_agent && captured == observed
}

// Rule — The active turn must be the only start row at the requested position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_turn_rule(turn, rows, sequence, started)))]
pub fn approval_turn(turn: u64, rows: usize, sequence: u64, started: Option<u64>) -> bool {
    rows == 1 && sequence == turn && started == Some(turn)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalReader {
    SingleFence,
    Window,
}

// Rule — The single-fence setting selects the buffered read before a window is opened.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_read_path_rule(buffered, result)))]
pub fn approval_read_path(buffered: bool) -> ApprovalReader {
    if buffered { ApprovalReader::SingleFence } else { ApprovalReader::Window }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalTurnRead {
    Empty,
    Read(u64),
    Invalid,
}

// Rule — A single-fence window supplies its own checked turn. An ordinary header must bound the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_active_turn_rule(active, head, reader, result)))]
pub fn approval_active_turn(active: Option<u64>, head: u64, reader: ApprovalReader) -> ApprovalTurnRead {
    match active {
        None => ApprovalTurnRead::Empty,
        Some(turn) if matches!(reader, ApprovalReader::SingleFence) => ApprovalTurnRead::Read(turn),
        Some(turn) if turn != 0 && turn <= head => ApprovalTurnRead::Read(turn),
        Some(_) => ApprovalTurnRead::Invalid,
    }
}

// Rule — An omitted retained-output preference withholds the original availability record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == approval_retained_rule(requested, value)))]
pub fn approval_retained<T>(requested: bool, value: Option<T>) -> Option<T> {
    if requested { value } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalOutput {
    ExitCode,
    ToolOutput,
    ToolUpdate,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalVisibility {
    Keep,
    Hide,
    OmitToolContent,
}

// Rule — Each visibility preference governs only its own event kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_visibility_rule(kind, exit_codes, output, result)))]
pub fn approval_visibility(kind: ApprovalOutput, exit_codes: bool, output: bool) -> ApprovalVisibility {
    match kind {
        ApprovalOutput::ExitCode if !exit_codes => ApprovalVisibility::Hide,
        ApprovalOutput::ToolOutput if !output => ApprovalVisibility::Hide,
        ApprovalOutput::ToolUpdate if !output => ApprovalVisibility::OmitToolContent,
        _ => ApprovalVisibility::Keep,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingFailure {
    Paused,
    Capacity,
    Missing,
    Forbidden,
    Conflict,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingResponse {
    Paused,
    Capacity,
    Conceal,
    GenerationChanged,
    Preparing,
    Unavailable,
}

// Rule — A generation conflict during submission is distinct from a conversation waiting for its Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_response_rule(submission, error, result)))]
pub fn binding_response(submission: bool, error: BindingFailure) -> BindingResponse {
    match error {
        BindingFailure::Paused => BindingResponse::Paused,
        BindingFailure::Capacity => BindingResponse::Capacity,
        BindingFailure::Missing | BindingFailure::Forbidden => BindingResponse::Conceal,
        BindingFailure::Conflict if submission => BindingResponse::GenerationChanged,
        BindingFailure::Conflict => BindingResponse::Preparing,
        BindingFailure::Other => BindingResponse::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderRefusal {
    AdmissionPaused,
    Forbidden,
    Invalid,
    NotReady,
    Unavailable,
    SenderInvalid,
    SenderUnsupported,
    SenderUnavailable,
}

// Rule — Preserve the exact public response and retry interval for the provider result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_refusal_rule(error, result)))]
pub fn provider_refusal(error: ProviderRefusal) -> (u16, Option<u16>) {
    match error {
        ProviderRefusal::AdmissionPaused => (503, Some(60)),
        ProviderRefusal::SenderInvalid | ProviderRefusal::Forbidden => (403, None),
        ProviderRefusal::SenderUnsupported => (422, None),
        ProviderRefusal::SenderUnavailable => (503, Some(5)),
        ProviderRefusal::Invalid => (400, None),
        ProviderRefusal::NotReady => (429, Some(2)),
        ProviderRefusal::Unavailable => (503, Some(1)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SetupDecision {
    Deliver,
    Retained,
    Erasing,
    Forbidden,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SetupFailure {
    Erasing,
    Forbidden,
    Other,
}

// Rule — A failed setup read cannot fall through to a retained event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_decision_rule(observation, result)))]
pub fn setup_decision<T>(observation: Result<Option<&T>, SetupFailure>) -> SetupDecision {
    match observation {
        Ok(Some(_)) => SetupDecision::Deliver,
        Ok(None) => SetupDecision::Retained,
        Err(SetupFailure::Erasing) => SetupDecision::Erasing,
        Err(SetupFailure::Forbidden) => SetupDecision::Forbidden,
        Err(SetupFailure::Other) => SetupDecision::Unavailable,
    }
}

// Rule — Keep the two supplied version numbers and the original event identifier together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_event_rule(envelope, activity, event, result)))]
pub fn context_event<'a>(envelope: u16, activity: Option<u64>, event: Option<&'a str>) -> Option<&'a str> {
    if event_context_versions_match(envelope, activity) { event } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingAdmission {
    KeyConflict,
    Missing,
    NotAdmissible,
    Retry,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingAdmissionFailure {
    KeyConflict,
    LedgerMissing,
    AccessMissing,
    StoreMissing,
    NotAdmissible,
    Conflict,
    KnownAborted,
    Other,
}

// Rule — Distinguish the missing partition, permanent rejection and retryable ledger conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_admission_rule(error, result)))]
pub fn binding_admission(error: BindingAdmissionFailure) -> BindingAdmission {
    match error {
        BindingAdmissionFailure::KeyConflict => BindingAdmission::KeyConflict,
        BindingAdmissionFailure::LedgerMissing
        | BindingAdmissionFailure::AccessMissing
        | BindingAdmissionFailure::StoreMissing => BindingAdmission::Missing,
        BindingAdmissionFailure::NotAdmissible => BindingAdmission::NotAdmissible,
        BindingAdmissionFailure::Conflict | BindingAdmissionFailure::KnownAborted => BindingAdmission::Retry,
        BindingAdmissionFailure::Other => BindingAdmission::Other,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedConflict {
    KeyReused,
    OrdinaryConflict,
    ReadFailure,
}

// Rule — The retained command distinguishes different input from an ordinary ledger conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_conflict_rule(observation, result)))]
pub fn retained_conflict<T, E>(observation: Result<Option<&T>, &E>) -> RetainedConflict {
    match observation {
        Ok(Some(_)) => RetainedConflict::KeyReused,
        Ok(None) => RetainedConflict::OrdinaryConflict,
        Err(_) => RetainedConflict::ReadFailure,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedRead {
    Buffered,
    Direct,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingContextRead {
    Setup(RetainedRead),
    Retained(RetainedRead),
}

// Rule — Use the setup only with the service and credential. A miss preserves the original read mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_context_read_rule(setup, credential, buffered, result)))]
pub fn binding_context_read<S, C>(
    setup: Option<&S>, credential: Option<&C>, buffered: bool,
) -> BindingContextRead {
    let retained = if buffered { RetainedRead::Buffered } else { RetainedRead::Direct };
    if setup.is_some() && credential.is_some() {
        BindingContextRead::Setup(retained)
    } else {
        BindingContextRead::Retained(retained)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlRead {
    Unauthenticated,
    Query,
    Permit,
}

// Rule — Authentication and any required credential take precedence over a malformed control query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_read_rule(caller, credential, mutation, query, result)))]
pub fn control_read<C, D, Q>(
    caller: Option<&C>, credential: Option<&D>, mutation: bool, query: Option<&Q>,
) -> ControlRead {
    if caller.is_none() || (mutation && credential.is_none()) {
        ControlRead::Unauthenticated
    } else if query.is_none() {
        ControlRead::Query
    } else {
        ControlRead::Permit
    }
}

// Rule — A missing header and a repeated header have the same cardinality refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_header_rule(first, second)))]
pub fn control_header(first: Option<&[u8]>, second: Option<&[u8]>) -> bool {
    first.is_some() && second.is_none()
}

// Rule — Select the original key only after a singleton header and byte and character validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_key_rule(first, result)))]
pub fn control_key(first: Option<&str>) -> Option<&str> {
    let text = response_nonblank(first)?;
    if text.as_bytes().len() > 256 {
        return None;
    }
    let control = text.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == ((character as u32) < 32 || 127 <= character as u32 <= 159)))]
        |character: char| (character as u32) < 32 || (127..=159).contains(&(character as u32)),
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(nonblank_response_text(text));
        assert(control == exists|i: int| 0 <= i < text@.len() &&
            ((#[trigger] text@[i] as u32) < 32 || 127 <= text@[i] as u32 <= 159));
        assert(!control == control_text(text));
    }
    if control { None } else { Some(text) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlCoordinates {
    Turn,
    Revision,
    Agent,
    Response,
    Accepted,
}

// Rule — Check each original field in refusal order before reading the control command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_coordinates_rule(turn, revision, agent, response, result)))]
pub fn control_coordinates(turn: u64, revision: u64, agent: &str, response: &str) -> ControlCoordinates {
    if !(1..=i64::MAX as u64).contains(&turn) {
        ControlCoordinates::Turn
    } else if !(1..=i64::MAX as u64).contains(&revision) {
        ControlCoordinates::Revision
    } else if control_key(Some(agent)).is_none() {
        ControlCoordinates::Agent
    } else if control_key(Some(response)).is_none() {
        ControlCoordinates::Response
    } else {
        ControlCoordinates::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlCommand {
    Cancel,
    Steer,
    ResolveApproval,
}

// Rule — Approval resolution alone requires a fresh approval-origin read before admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_origin_rule(command)))]
pub fn control_origin(command: ControlCommand) -> bool {
    matches!(command, ControlCommand::ResolveApproval)
}

// Rule — The queued response cannot be the active response selected by send-now.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_distinct_rule(source, active)))]
pub fn queued_distinct(source: &str, active: &str) -> bool {
    source != active
}

// Rule — A supplied admission order must be positive and fit the signed ledger range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_limit_rule(after, limit, result)))]
pub fn queued_limit(after: Option<u64>, limit: Option<usize>) -> Option<usize> {
    let count = limit.unwrap_or(4);
    if !(1..=4).contains(&count) {
        return None;
    }
    if let Some(position) = after {
        if position == 0 || position > i64::MAX as u64 {
            return None;
        }
    }
    Some(count)
}

// Rule — A queued item must be strictly later than the supplied exclusive cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_row_rule(after, order)))]
pub fn queued_row(after: Option<u64>, order: u64) -> bool {
    order > after.unwrap_or(0)
}

// Rule — Carry the last returned order only when one more item exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_cursor_rule(last, next)))]
pub fn queued_cursor(last: Option<u64>, next: Option<u64>) -> Option<u64> {
    if next.is_some() { last } else { None }
}

// Rule — Never advertise an item as eligible solely because the caller asked to see its eligibility.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_eligibility_rule(requested, eligible)))]
pub fn queued_eligibility(requested: bool, eligible: bool) -> Option<bool> {
    if requested { Some(eligible) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ControlBodyKind {
    Decoded,
    Data,
    Json,
}

// Rule — Preserve a malformed body separately from valid JSON with an invalid shape.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_body_rule(kind, result)))]
pub fn control_body(kind: ControlBodyKind) -> Option<u16> {
    match kind {
        ControlBodyKind::Decoded => None,
        ControlBodyKind::Data => Some(422),
        ControlBodyKind::Json => Some(400),
    }
}

// Rule — A quoted preference field is ignored in its entirety, even if a later member looks valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == send_now_preference_rule(field@)))]
pub fn send_now_preference(field: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= field.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] field@[i] != b'"',
        decreases field.len() - index
    ))]
    while index < field.len() {
        if field[index] == b'"' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptPath {
    Other,
    Private,
    Timed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CONTROL_RECEIPT_PATH: &str =
    "/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup";

// Rule — Only the matched lookup POST installs the ingress deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_path_rule(path, method, result)))]
pub fn receipt_path(path: Option<&str>, method: &str) -> ReceiptPath {
    if path != Some(CONTROL_RECEIPT_PATH) {
        ReceiptPath::Other
    } else if method == "POST" {
        ReceiptPath::Timed
    } else {
        ReceiptPath::Private
    }
}

// Rule — The completion time is strictly before the original deadline, including on a successful reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receipt_completion_rule(remaining, reply)))]
pub fn receipt_completion<T>(remaining: u128, reply: Option<&T>) -> bool {
    remaining > 0 && reply.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptDeadlineChoice {
    Ingress,
    Data,
}

// Rule — Data access uses at most the supplied budget and may never extend an existing deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_budget_rule(remaining, maximum, result)))]
pub fn receipt_budget(remaining: Option<u128>, maximum: u128) -> ReceiptDeadlineChoice {
    match remaining {
        Some(value) if value <= maximum => ReceiptDeadlineChoice::Ingress,
        _ => ReceiptDeadlineChoice::Data,
    }
}

// Rule — Only a cancellation may enter the control receipt reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receipt_command_rule(command)))]
pub fn receipt_command(command: ControlCommand) -> bool {
    matches!(command, ControlCommand::Cancel)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptRefusal {
    Missing,
    Authentication,
    Forbidden,
    Query,
    Admit,
}

// Rule — Apply endpoint availability, authentication and the input receipt binding restriction before decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_refusal_rule(enabled, input, source, credential, query, result)))]
pub fn receipt_refusal<D,Q>(
    enabled: bool, input: bool, source: Option<BindingSource>, credential: Option<&D>, query: Option<&Q>,
) -> ReceiptRefusal {
    if !enabled {
        ReceiptRefusal::Missing
    } else if source.is_none() || credential.is_none() {
        ReceiptRefusal::Authentication
    } else if input && matches!(source, Some(BindingSource::Binding)) {
        ReceiptRefusal::Forbidden
    } else if !input && query.is_none() {
        ReceiptRefusal::Query
    } else {
        ReceiptRefusal::Admit
    }
}

// Rule — Preserve the original receipt key only when the request has exactly one textual value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_key_rule(first, second, result)))]
pub fn receipt_key<'a>(first: Option<&'a str>, second: Option<&[u8]>) -> Option<&'a str> {
    if second.is_none() { first } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptObservation {
    Admitted,
    Unknown,
    Unauthenticated,
    Refusal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptError {
    Revoked,
    Other,
}

// Rule — Distinguish an indeterminate miss from a revoked independent caller and other read failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_observation_rule(source, observation, result)))]
pub fn receipt_observation<T>(
    source: BindingSource, observation: Result<Option<&T>, ReceiptError>,
) -> ReceiptObservation {
    match observation {
        Ok(Some(_)) => ReceiptObservation::Admitted,
        Ok(None) => ReceiptObservation::Unknown,
        Err(ReceiptError::Revoked) if matches!(source, BindingSource::Independent) => ReceiptObservation::Unauthenticated,
        Err(_) => ReceiptObservation::Refusal,
    }
}

// Rule — Decode one canonical positive decimal admission order without truncation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_after_rule(bytes@, result)))]
pub fn receipt_after(bytes: &[u8]) -> Option<u64> {
    let after = parse_decimal_bytes(bytes)?;
    if after == 0 || after > i64::MAX as u64 { None } else { Some(after) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InputReceipt {
    ExternalEvent,
    ReadOnly,
    Legacy,
}

// Rule — The input receipt reader handles only ordinary Agent input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures input_receipt_rule(event, read_only, result)))]
pub fn input_receipt<T>(event: Option<&T>, read_only: bool) -> InputReceipt {
    if event.is_some() {
        InputReceipt::ExternalEvent
    } else if read_only {
        InputReceipt::ReadOnly
    } else {
        InputReceipt::Legacy
    }
}

// Rule — Preserve the original UTF-8 text only when a nonblank interruption fits the message limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == interruption_text_rule(text, limit)))]
pub fn interruption_text(text: &str, limit: usize) -> bool {
    text.as_bytes().len() <= limit && response_nonblank(Some(text)).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InterruptionResult {
    Accepted,
    Stale,
    Unsupported,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InterruptionFailure {
    NotAdmitted,
    CapabilityUnsupported,
    Admission,
}

// Rule — Only the committed operation can publish both the interruption and its separate response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interruption_result_rule(observed, result)))]
pub fn interruption_result<T>(observed: Result<&T, InterruptionFailure>) -> InterruptionResult {
    match observed {
        Ok(_) => InterruptionResult::Accepted,
        Err(InterruptionFailure::NotAdmitted) => InterruptionResult::Stale,
        Err(InterruptionFailure::CapabilityUnsupported) => InterruptionResult::Unsupported,
        Err(InterruptionFailure::Admission) => InterruptionResult::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPolicy {
    Concealed,
    RetainedOutput,
}

// Rule — A normal response observes the requested receipt through the concealed reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_read_policy_rule(policy)))]
pub fn response_read_policy(policy: ReadPolicy) -> bool {
    matches!(policy, ReadPolicy::Concealed)
}

// Rule — Omit the limit to use the command review maximum. A supplied value must be in range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == review_limit_rule(limit, maximum)))]
pub fn review_limit(limit: Option<usize>, maximum: usize) -> Option<usize> {
    let selected = limit.unwrap_or(maximum);
    if selected == 0 || selected > maximum { None } else { Some(selected) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SubmissionProblem {
    Credential,
    Json,
    DuplicateKey,
    Key,
    Event,
    Generation,
}

// Rule — A credential is required before malformed JSON can be reported.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures submission_body_rule(caller, body, result)))]
pub fn submission_body<C, T>(
    caller: Option<C>, body: Result<T, ()>,
) -> Result<(C, T), SubmissionProblem> {
    let caller = caller.ok_or(SubmissionProblem::Credential)?;
    match body {
        Ok(value) => Ok((caller, value)),
        Err(()) => Err(SubmissionProblem::Json),
    }
}

// Rule — Only an absent key permits generation. A repeated key takes precedence over malformed text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == submission_key_rule(first, second)))]
pub fn submission_key<'a>(
    first: Option<Result<&'a str, ()>>, second: Option<&[u8]>,
) -> Result<Option<&'a str>, SubmissionProblem> {
    if second.is_some() {
        return Err(SubmissionProblem::DuplicateKey);
    }
    match first {
        Some(Ok(key)) => Ok(Some(key)),
        Some(Err(())) => Err(SubmissionProblem::Key),
        None => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SubmissionPath<A> {
    Binding { generation: Option<u64>, parse_alias: Option<A> },
    Minimal,
    Stream,
}

// Rule — Binding credentials alone may carry events or a generation. A keyed personal alias may request a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures submission_path_rule(source, event, generation, alias, conversation, key, minimal, result)))]
pub fn submission_path<A, E>(
    source: BindingSource, event: Option<&E>, generation: Option<Option<u64>>, alias: Option<A>,
    conversation: Option<&E>, key: Option<&str>, minimal: bool,
) -> Result<SubmissionPath<A>, SubmissionProblem> {
    if matches!(source, BindingSource::Binding) {
        let generation = match generation {
            None => None,
            Some(Some(value)) if value > 0 => Some(value),
            _ => return Err(SubmissionProblem::Generation),
        };
        let parse_alias = if conversation.is_some() { None } else { alias };
        return Ok(SubmissionPath::Binding { generation, parse_alias });
    }
    if event.is_some() {
        return Err(SubmissionProblem::Event);
    }
    if generation.is_some() {
        return Err(SubmissionProblem::Generation);
    }
    if alias.is_some() && key.is_some() && minimal {
        Ok(SubmissionPath::Minimal)
    } else {
        Ok(SubmissionPath::Stream)
    }
}

// Rule — The independently resolved URL Agent must equal the selected Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == submission_alias_rule(url, selected)))]
pub fn submission_alias(url: &str, selected: &str) -> bool {
    url == selected
}

// Rule — Only an external event with a pinned sender policy receives a sender revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == submission_revision_rule(event, revision)))]
pub fn submission_revision<E>(event: Option<&E>, revision: Option<u64>) -> Option<u64> {
    if event.is_some() { revision } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SubmissionFailure {
    KeyConflict,
    RolledBack,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SubmissionRefusal {
    ReplaySender,
    RetainedConflict,
    KeyConflict,
    Binding,
    Aborted,
    Personal,
}

// Rule — Only a binding key conflict on an external event without sender policy can recover a retained sender.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures submission_failure_rule(source, failure, event, revision, key, result)))]
pub fn submission_failure<E>(
    source: BindingSource, failure: SubmissionFailure, event: Option<&E>,
    revision: Option<u64>, key: Option<&str>,
) -> SubmissionRefusal {
    if matches!(source, BindingSource::Binding) {
        if matches!(failure, SubmissionFailure::KeyConflict) {
            if event.is_some() && revision.is_none() {
                return SubmissionRefusal::ReplaySender;
            }
            return SubmissionRefusal::RetainedConflict;
        }
        return SubmissionRefusal::Binding;
    }
    match failure {
        SubmissionFailure::KeyConflict => SubmissionRefusal::KeyConflict,
        SubmissionFailure::RolledBack if key.is_some() => SubmissionRefusal::Aborted,
        _ => SubmissionRefusal::Personal,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MinimalReceiptFailure {
    Expired,
    MissingResponse,
}

// Rule — At the credential deadline or later, no receipt identifiers may be disclosed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == minimal_receipt_rule(position, response)))]
pub fn minimal_receipt<'a>(
    position: Option<Ordering>, response: Option<&'a str>,
) -> Result<&'a str, MinimalReceiptFailure> {
    if matches!(position, Some(Ordering::Equal | Ordering::Greater)) {
        return Err(MinimalReceiptFailure::Expired);
    }
    response.ok_or(MinimalReceiptFailure::MissingResponse)
}

// Rule — HTTP server errors have a 5xx class. Only 429 and 503 carry the default retry delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == submission_envelope_rule(status)))]
pub fn submission_envelope(status: u16) -> (&'static str, Option<&'static str>) {
    let kind = if status >= 500 && status < 600 { "server_error" } else { "invalid_request_error" };
    let retry = if matches!(status, 429 | 503) { Some("1") } else { None };
    (kind, retry)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResponseReadFailure<C, E> {
    Command(C),
    Header(E),
    Source(E),
    Release(E),
    SourceAndRelease { source: E, release: E },
    Receipt,
    Projection,
    Pagination,
    ReviewRequired,
    Deadline,
    Expired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadAction<C, E> {
    Command(C),
    Read(E),
    Page,
    Review,
    Deadline,
    Expired,
    Server,
}

// Rule — A failed release supersedes the source error. Keep the original fault for the selected reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_action_rule(failure, result)))]
pub fn read_action<C, E>(failure: ResponseReadFailure<C, E>) -> ReadAction<C, E> {
    match failure {
        ResponseReadFailure::Command(error) => ReadAction::Command(error),
        ResponseReadFailure::Header(error)
        | ResponseReadFailure::Source(error)
        | ResponseReadFailure::Release(error)
        | ResponseReadFailure::SourceAndRelease { release: error, .. } => ReadAction::Read(error),
        ResponseReadFailure::Pagination => ReadAction::Page,
        ResponseReadFailure::ReviewRequired => ReadAction::Review,
        ResponseReadFailure::Deadline => ReadAction::Deadline,
        ResponseReadFailure::Expired => ReadAction::Expired,
        ResponseReadFailure::Receipt | ResponseReadFailure::Projection => ReadAction::Server,
    }
}

// Rule — Only review-required failures disclose the review code in the stream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_stream_code_rule(failure)))]
pub fn read_stream_code<C, E>(failure: &ResponseReadFailure<C, E>) -> &'static str {
    if matches!(failure, ResponseReadFailure::ReviewRequired) {
        "response_review_required"
    } else {
        "response_observation_unavailable"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFault {
    Missing,
    Mismatch,
    Advanced,
    Integrity,
    Dependency,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReadDisclosure {
    Missing,
    Review,
    Unavailable,
}

// Rule — The public status distinguishes a missing Agent and a command output mismatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_disclosure_rule(fault, result)))]
pub fn read_disclosure(fault: ReadFault) -> ReadDisclosure {
    match fault {
        ReadFault::Missing => ReadDisclosure::Missing,
        ReadFault::Mismatch => ReadDisclosure::Review,
        _ => ReadDisclosure::Unavailable,
    }
}

// Rule — Source mismatch becomes a review refusal. Keep all unrelated source errors intact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_observation_rule(fault, error, result)))]
pub fn source_observation<E>(fault: ReadFault, error: E) -> Result<E, ()> {
    if matches!(fault, ReadFault::Mismatch) { Err(()) } else { Ok(error) }
}

// Rule — Only an advanced source with no release failure permits a capture retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_advanced_rule(source)))]
pub fn read_advanced(source: Option<ReadFault>) -> bool {
    matches!(source, Some(ReadFault::Advanced))
}

// Rule — A lost shared subscription permits trying the original owner's independent durable path only on dependency loss.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_recovery_rule(fault, lost)))]
pub fn read_recovery(fault: ReadFault, lost: Option<bool>) -> bool {
    matches!(fault, ReadFault::Dependency) && lost == Some(true)
}

// Rule — A review hold prevents every output binding from reaching its reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_review_rule(observed)))]
pub fn read_review<T>(observed: (bool, Option<T>)) -> Result<Option<T>, ()> {
    let (review, binding) = observed;
    if review { Err(()) } else { Ok(binding) }
}

// Rule — Preserve the two source-specific categories for integrity and capture changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_category_rule(fault, fallback)))]
pub fn read_category_name(fault: ReadFault, fallback: &'static str) -> &'static str {
    match fault {
        ReadFault::Advanced => "capture_advanced",
        ReadFault::Integrity => "integrity",
        _ => fallback,
    }
}

// Rule — Keep absence, active custody and lost custody distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == read_custody_rule(lost)))]
pub fn read_custody(lost: Option<bool>) -> &'static str {
    match lost {
        Some(true) => "lost",
        Some(false) => "held",
        None => "none",
    }
}

// Rule — A local sender line can be requested only with both the original router and the external event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == sender_route_rule(router, event)))]
pub fn sender_route<R, E>(router: Option<R>, event: Option<E>) -> Option<(R,E)> {
    Some((router?, event?))
}

// Rule — Retained observations precede all fresh sender verification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == sender_observation_rule(stored)))]
pub fn sender_observation<T>(stored: Option<T>) -> Result<T, ()> {
    stored.ok_or(())
}

// Rule — Prefix exactly one text item and keep the full ordered message.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires old(content).len() < usize::MAX,
    ensures sender_prefix_rule(old(content)@, leading, final(content)@)
))]
pub fn sender_prefix<T>(content: &mut Vec<T>, leading: T) {
    content.insert(0, leading);
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseReceipt<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub response: Option<&'a str>,
    pub admitted: &'a str,
    pub order: u64,
    pub cursor: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReceiptRead {
    Continue,
    Mismatch,
    Review,
}

// Rule — The original receipt must match every current field before considering a review hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_read_rule(original, current, review, result)))]
pub fn receipt_read(original: ResponseReceipt<'_>, current: ResponseReceipt<'_>, review: bool) -> ReceiptRead {
    let same_response = match (original.response, current.response) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    if original.command != current.command || original.agent != current.agent
        || !same_response || original.admitted != current.admitted
        || original.order != current.order || original.cursor != current.cursor
    {
        return ReceiptRead::Mismatch;
    }
    if review { ReceiptRead::Review } else { ReceiptRead::Continue }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResponseDispatch<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub operation: u8,
    pub fence: u64,
    pub turn: u64,
    pub fenced_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingRelease {
    Send,
    Refresh,
    Review,
}

// Rule — A queued response can acquire a binding but must rebuild its unreleased page before sending it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_release_rule(buffered, current, result)))]
pub fn binding_release(buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>) -> BindingRelease {
    let Some(old) = buffered else {
        return if current.is_none() { BindingRelease::Send } else { BindingRelease::Refresh };
    };
    let Some(new) = current else { return BindingRelease::Review };
    if old.agent == new.agent && old.command == new.command && old.operation == new.operation
        && old.fence == new.fence && old.turn == new.turn && old.fenced_at == new.fenced_at
    {
        BindingRelease::Send
    } else {
        BindingRelease::Review
    }
}

// Rule — A preflight expecting a bound first page cannot publish an unbound reader.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_refresh_rule(prepare, first, buffered, current)))]
pub fn binding_refresh(
    prepare: bool, first: bool, buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>,
) -> bool {
    if prepare && first && current.is_none() {
        return false;
    }
    !matches!(binding_release(buffered, current), BindingRelease::Review)
}

// Rule — The initial legacy cursor must have a successor and identify an existing durable event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == legacy_start_rule(after, count)))]
pub fn legacy_start(after: Option<u64>, count: u64) -> Option<u64> {
    match after {
        None => Some(0),
        Some(index) if index < count => Some(index + 1),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseFrameId {
    Unnumbered,
    Number(u64),
    Invalid,
}

// Rule — A connection error has no durable replay ID, even when it carries the next sequence number.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures frame_id_rule(kind, number, result)))]
pub fn response_frame_id(kind: &str, number: Option<u64>) -> ResponseFrameId {
    if kind == "error" {
        return ResponseFrameId::Unnumbered;
    }
    match number {
        Some(value) => ResponseFrameId::Number(value),
        None => ResponseFrameId::Invalid,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationNotice {
    Review,
    Pagination,
    Ended,
}

// Rule — Keep the two explicit observation notices distinct from generic reconnect guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_notice_rule(code, result)))]
pub fn observation_notice(code: &str) -> ObservationNotice {
    if code == "response_review_required" {
        return ObservationNotice::Review;
    }
    if code == "response_pagination_required" {
        return ObservationNotice::Pagination;
    }
    ObservationNotice::Ended
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponsePageEntry {
    Add(usize),
    NextPage,
    TooLarge,
}

// Rule — A single oversized event is refused. A full page retains the next event at the original cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_page_entry_rule(count, used, size, limit, result)))]
pub fn response_page_entry(count: usize, used: usize, size: usize, limit: usize) -> ResponsePageEntry {
    if size > limit {
        return ResponsePageEntry::TooLarge;
    }
    if count >= 200 || used > limit - size {
        return ResponsePageEntry::NextPage;
    }
    ResponsePageEntry::Add(used + size)
}

// Rule — A fully consumed page can be cached only if it reaches the current authorized head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == response_page_seen_rule(more, through, head)))]
pub fn response_page_seen(more: bool, through: u64, head: u64) -> bool {
    !more && through == head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayOpening {
    Probe,
    Preflight,
    Queued,
    Shared,
}

// Rule — Probe a shared bound turn first. A queued or shared read can open a metadata page after review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_opening_rule(enabled, observed, known_bound, result)))]
pub fn replay_opening<T>(enabled: bool, observed: Option<T>, known_bound: Option<bool>) -> ReplayOpening {
    let shared = enabled && observed.is_some();
    match (shared, known_bound) {
        (_, Some(false)) => ReplayOpening::Queued,
        (true, Some(true)) => ReplayOpening::Probe,
        (true, None) => ReplayOpening::Shared,
        (false, _) => ReplayOpening::Preflight,
    }
}

// Rule — The ordinary reader uses pages when configured or when the source is indexed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == replay_format_rule(paged, indexed)))]
pub fn replay_format(paged: bool, indexed: bool) -> bool {
    indexed || paged
}

// Rule — A legacy stream emits at most one failure frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == observation_failure_rule(failed, code)))]
pub fn observation_failure(failed: bool, code: &'static str) -> Option<&'static str> {
    if failed { None } else { Some(code) }
}

// Rule — A response without a shared subscription may use fallback only for an eligible personal owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == replay_fallback_rule(observation, personal, enabled)))]
pub fn replay_fallback<T>(observation: Option<&T>, personal: bool, enabled: bool) -> bool {
    observation.is_none() && personal && enabled
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRefusal {
    LiveCapacity,
    LiveUnavailable,
    Query,
    Cursor,
    Incarnation,
    BeyondHead,
    History,
    Unavailable,
    Missing,
    ExternalApprovalCapability,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AgentReadFault {
    Missing,
    Forbidden,
    AccessMissing,
    AccessDenied,
    UnsafeShare,
    StoreMissing,
    NotMember,
    Corrupt,
    InvalidPage,
    Other,
}

// Rule — Conceal the same missing and unauthorized resources. Keep integrity and cursor failures separate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_read_refusal_rule(fault, result)))]
pub fn agent_read_refusal(fault: AgentReadFault) -> AgentRefusal {
    match fault {
        AgentReadFault::Corrupt => AgentRefusal::History,
        AgentReadFault::InvalidPage => AgentRefusal::BeyondHead,
        AgentReadFault::Other => AgentRefusal::Unavailable,
        _ => AgentRefusal::Missing,
    }
}

// Rule — An invalid cursor, a changed incarnation and a future position are distinct public errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cursor_refusal_rule(fault, result)))]
pub fn cursor_refusal(fault: CursorRefusal) -> AgentRefusal {
    match fault {
        CursorRefusal::Malformed => AgentRefusal::Cursor,
        CursorRefusal::WrongIncarnation => AgentRefusal::Incarnation,
        CursorRefusal::BeyondHead => AgentRefusal::BeyondHead,
    }
}

// Rule — A live capacity failure uses the relay response. Other Agent events use their fixed public status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_http_rule(error, result)))]
pub fn agent_http(error: AgentRefusal) -> Option<u16> {
    match error {
        AgentRefusal::LiveCapacity | AgentRefusal::LiveUnavailable => None,
        AgentRefusal::Query | AgentRefusal::Cursor | AgentRefusal::BeyondHead => Some(400),
        AgentRefusal::Incarnation | AgentRefusal::ExternalApprovalCapability => Some(409),
        AgentRefusal::Missing => Some(404),
        AgentRefusal::History | AgentRefusal::Unavailable => Some(503),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeniedFrame {
    Stop,
    Recheck,
    Resume,
}

// Rule — A denied durable frame always closes. A failed live wake closes before the reader can continue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures denied_frame_rule(live, wake, failed, result)))]
pub fn denied_frame(live: bool, wake: bool, failed: bool) -> DeniedFrame {
    if !live {
        return DeniedFrame::Stop;
    }
    if !wake {
        return DeniedFrame::Recheck;
    }
    if failed { DeniedFrame::Stop } else { DeniedFrame::Resume }
}

// Rule — Terminal diagnostics require the original terminal cursor and turn and an active observer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == terminal_trace_rule(terminal, observer)))]
pub fn terminal_trace<C, T>(terminal: Option<(C, C)>, observer: Option<T>) -> Option<((C, C), T)> {
    Some((terminal?, observer?))
}

// Rule — Publish the fixed, nonsecret code and guidance for each Agent event refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_problem_rule(error, result)))]
pub fn agent_problem(error: AgentRefusal) -> (&'static str, &'static str) {
    match error {
        AgentRefusal::LiveCapacity => ("relay_observer_capacity_exhausted", "Agent observation capacity is temporarily unavailable."),
        AgentRefusal::LiveUnavailable => ("agent_owner_unavailable", "Agent observation capacity is temporarily unavailable."),
        AgentRefusal::Query => ("invalid_agent_events_query", "Supply the documented Agent event query exactly once per field."),
        AgentRefusal::Cursor => ("invalid_agent_cursor", "Supply a valid cursor from this Agent event API."),
        AgentRefusal::Incarnation => ("agent_incarnation_changed", "The cursor does not belong to this Agent incarnation."),
        AgentRefusal::BeyondHead => ("agent_cursor_beyond_head", "The cursor exceeds this Agent's durable history head."),
        AgentRefusal::History => ("agent_history_unavailable", "The requested Agent history cannot be verified."),
        AgentRefusal::Unavailable => ("agent_read_unavailable", "Agent history is temporarily unavailable."),
        AgentRefusal::Missing => ("agent_not_found", "The Agent is unavailable to this caller."),
        AgentRefusal::ExternalApprovalCapability => ("external_approval_capability_required", "This conversation requires external approval support. Reload with a compatible client."),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SeenCommand<'a> {
    pub receipt: ResponseReceipt<'a>,
    pub dispatch: Option<ResponseDispatch<'a>>,
    pub deferred: Option<&'a str>,
    pub queue_deadline: &'a str,
    pub status: u8,
    pub turn: Option<u64>,
    pub observed: Option<u64>,
    pub delivery: Option<u8>,
    pub failure: Option<u8>,
    pub review: bool,
    pub metadata: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct SeenHeader<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub generation: Option<u64>,
    pub active: Option<u64>,
    pub head: u64,
}

// Rule — All ordered metadata keys and values must agree, including their multiplicity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == seen_metadata_rule(left@, right@)))]
pub fn seen_metadata(left: &[&str], right: &[&str]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left.len() == right.len(),
            index <= left.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i]@ == right@[i]@,
        decreases left.len() - index
    ))]
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A cached reading can be reused only when its entire command and current Agent header are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == seen_reading_rule(old, old_head, new, new_head)))]
pub fn seen_reading(
    old: SeenCommand<'_>, old_head: SeenHeader<'_>, new: SeenCommand<'_>, new_head: SeenHeader<'_>,
) -> bool {
    if old_head.agent != new_head.agent || old_head.created_at != new_head.created_at
        || old_head.generation != new_head.generation || old_head.active != new_head.active
        || old_head.head != new_head.head
    {
        return false;
    }
    if !matches!(receipt_read(old.receipt, new.receipt, false), ReceiptRead::Continue)
        || !matches!(binding_release(old.dispatch, new.dispatch), BindingRelease::Send)
    {
        return false;
    }
    if old.queue_deadline != new.queue_deadline || old.status != new.status
        || old.turn != new.turn || old.observed != new.observed || old.delivery != new.delivery
        || old.failure != new.failure || old.review != new.review
    {
        return false;
    }
    match (old.deferred, new.deferred) {
        (Some(left), Some(right)) if left == right => {}
        (None, None) => {}
        _ => return false,
    }
    seen_metadata(old.metadata, new.metadata)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OutputCursor {
    Initial,
    Indexed(u64),
    Legacy(usize),
    Invalid,
}

// Rule — Keep the source named by the cursor. A present field needs a usable offset for that source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_cursor_rule(field, result)))]
pub fn output_cursor(field: Option<Option<(&str, Option<u64>)>>) -> OutputCursor {
    let Some(parsed) = field else { return OutputCursor::Initial };
    let Some((kind, offset)) = parsed else { return OutputCursor::Invalid };
    if kind == "indexed" {
        return match offset {
            Some(n) => OutputCursor::Indexed(n),
            None => OutputCursor::Invalid,
        };
    }
    if kind == "legacy" {
        if let Some(n) = offset {
            if n <= usize::MAX as u64 { return OutputCursor::Legacy(n as usize); }
        }
    }
    OutputCursor::Invalid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct OutputSpan {
    pub next: usize,
    pub more: bool,
}

// Rule — A legacy page may start exactly at the end. Return at most one output item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_output_rule(start, count, result)))]
pub fn legacy_output(start: usize, count: usize) -> Option<OutputSpan> {
    if start > count {
        return None;
    }
    let next = if start == count { count } else { start + 1 };
    Some(OutputSpan { next, more: next < count })
}

// Rule — Reserve 2,048 bytes for the output page's envelope before accepting its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == output_budget_rule(bytes, limit)))]
pub fn output_budget(bytes: Option<usize>, limit: usize) -> bool {
    match bytes {
        Some(payload) if payload <= limit => limit - payload >= 2048,
        _ => false,
    }
}

// Rule — A retained-output cursor includes exactly 64 hexadecimal bytes after its literal prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retained_id_rule(id@)))]
pub fn retained_id(id: &[u8]) -> bool {
    if id.len() != 73 || id[0] != b'r' || id[1] != b'e' || id[2] != b't'
        || id[3] != b'a' || id[4] != b'i' || id[5] != b'n'
        || id[6] != b'e' || id[7] != b'd' || id[8] != b'_'
    {
        return false;
    }
    let mut i = 9;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            id.len() == 73,
            9 <= i <= 73,
            forall|j: int| 9 <= j < i ==> retained_hex_digit(#[trigger] id@[j]),
        decreases 73 - i
    ))]
    while i < id.len() {
        if !id[i].is_ascii_hexdigit() {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — A retained cursor may only ask for an existing bound page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retained_page_rule(binding, cursor)))]
pub fn retained_page<T>(binding: Option<&T>, cursor: Option<&str>) -> bool {
    binding.is_some() || cursor.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ResponseQuery {
    Events,
    Output,
    Retrieve,
}

// Rule — Only the exact events and output suffixes select specialized query decoders.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_query_rule(suffix, result)))]
pub fn response_query(suffix: Option<&str>) -> ResponseQuery {
    if let Some(suffix) = suffix {
        if suffix == "events" { return ResponseQuery::Events; }
        if suffix == "output" { return ResponseQuery::Output; }
    }
    ResponseQuery::Retrieve
}

// Rule — An ordinary retrieval accepts only a decoded query with no fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retrieve_query_rule(fields)))]
pub fn retrieve_query(fields: Option<usize>) -> bool {
    matches!(fields, Some(0))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PageRetryHint<E> {
    Header(E),
    Release(E),
    Source(ReadFault),
    SourceAndRelease { source: ReadFault, release: E },
    LedgerUnavailable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PageRetry<E> {
    Stop,
    Recover(E),
    Resume,
    Recapture,
}

// Rule — Only one recovery can spend the remaining retry budget. Revalidate a paired release failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_retry_rule(available, observation, failure, result)))]
pub fn page_retry<T,E>(available: bool, observation: Option<&T>, failure: PageRetryHint<E>) -> PageRetry<E> {
    if !available { return PageRetry::Stop; }
    match failure {
        PageRetryHint::Header(error) | PageRetryHint::Release(error) => PageRetry::Recover(error),
        PageRetryHint::SourceAndRelease { source: ReadFault::Dependency | ReadFault::Advanced, release } => PageRetry::Recover(release),
        PageRetryHint::LedgerUnavailable if observation.is_some() => PageRetry::Resume,
        PageRetryHint::Source(ReadFault::Advanced) => PageRetry::Recapture,
        _ => PageRetry::Stop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DiagnosticDelivery {
    Ignore,
    First,
    Closing,
}

// Rule — Report the first recovery and every terminal closure. Suppress later recovery notices.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_delivery_rule(recorded, recovery, result)))]
pub fn diagnostic_delivery(recorded: bool, recovery: Option<&str>) -> DiagnosticDelivery {
    if recovery.is_none() {
        DiagnosticDelivery::Closing
    } else if recorded {
        DiagnosticDelivery::Ignore
    } else {
        DiagnosticDelivery::First
    }
}

// Rule — Only an integrity fault during source projection exposes the rejected proof location.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == diagnostic_site_rule(stage, category)))]
pub fn diagnostic_site(stage: &str, category: &str) -> bool {
    stage == "source_projection" && category == "integrity"
}

// Rule — Preserve the first undelivered cursor in the opening diagnostic, saturating at the unsigned limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == diagnostic_cursor_rule(after)))]
pub fn diagnostic_cursor(after: Option<u64>) -> u64 {
    match after {
        Some(position) => position.saturating_add(1),
        None => 0,
    }
}

// Rule — Record the request method selected by the actual route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == diagnostic_method_rule(post)))]
pub fn diagnostic_method(post: bool) -> &'static str {
    if post { "POST" } else { "GET" }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DiagnosticSource {
    Command(&'static str),
    Header(&'static str),
    Source(&'static str),
    Release(&'static str),
    Both(&'static str, &'static str),
    Receipt,
    Projection,
    Pagination,
    Review,
    Deadline,
    Expired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DiagnosticFields {
    pub stage: &'static str,
    pub category: &'static str,
    pub release: Option<&'static str>,
}

// Rule — Preserve the source and release categories together, with the capture stage reserved for an advanced source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_fields_rule(source, result)))]
pub fn diagnostic_fields(source: DiagnosticSource) -> DiagnosticFields {
    let (stage, category, release) = match source {
        DiagnosticSource::Command(label) => ("command_read", label, None),
        DiagnosticSource::Header(label) => ("header_read", label, None),
        DiagnosticSource::Source(label) => {
            let stage = if label == "capture_advanced" { "capture_open" } else { "source_projection" };
            (stage, label, None)
        }
        DiagnosticSource::Both(label, release) => {
            let stage = if label == "capture_advanced" { "capture_open" } else { "source_projection" };
            (stage, label, Some(release))
        }
        DiagnosticSource::Release(label) => ("refresh_authorization", label, Some(label)),
        DiagnosticSource::Receipt => ("receipt_check", "receipt_mismatch", None),
        DiagnosticSource::Projection => ("source_projection", "invalid_projection", None),
        DiagnosticSource::Pagination => ("source_projection", "pagination_required", None),
        DiagnosticSource::Review => ("command_read", "response_review_required", None),
        DiagnosticSource::Deadline => ("refresh", "deadline", None),
        DiagnosticSource::Expired => ("refresh_authorization", "expired", None),
    };
    DiagnosticFields { stage, category, release }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PageState {
    pub failed: bool,
    pub first: bool,
    pub prepared: bool,
    pub pending: usize,
    pub pagination: bool,
    pub terminal: bool,
    pub more: bool,
    pub after: Option<u64>,
    pub last: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum PageAction {
    End,
    InvalidCursor,
    Frame,
    Pagination,
    Terminal,
    Wait,
    Refresh,
}

// Rule — A prepared page checks the original cursor before any frame. Drain queued frames before ending or waiting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_action_rule(state,result)))]
pub fn page_action(state: PageState) -> PageAction {
    if state.failed {
        return PageAction::End;
    }
    if state.first && state.prepared && !response_page_cursor(state.after, state.last) {
        return PageAction::InvalidCursor;
    }
    if state.pending != 0 {
        return PageAction::Frame;
    }
    if state.pagination {
        return PageAction::Pagination;
    }
    if state.terminal {
        return PageAction::Terminal;
    }
    if !state.more && (!state.first || state.prepared) {
        return PageAction::Wait;
    }
    PageAction::Refresh
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PageFault {
    HeaderCursor,
    SourceCursor,
    Other,
}

// Rule — Before headers only a source-only cursor error with an explicit position is public. During streaming a header cursor error also qualifies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_refusal_rule(opening, after, fault, result)))]
pub fn page_refusal(opening: bool, after: Option<u64>, fault: PageFault) -> bool {
    if opening {
        return after.is_some() && matches!(fault, PageFault::SourceCursor);
    }
    matches!(fault, PageFault::HeaderCursor | PageFault::SourceCursor)
}

// Rule — A durable sequence can enter a pending page or signal progress only at or beyond the outstanding cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_reaches_rule(next, sequence, result)))]
pub fn page_reaches(next: u64, sequence: Option<u64>) -> bool {
    matches!(sequence, Some(n) if n >= next)
}

// Rule — Live observation and durable recovery both require bounded page reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_bounded_rule(observation, durable, result)))]
pub fn page_bounded<T>(observation: Option<&T>, durable: bool) -> bool {
    observation.is_some() || durable
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedOffset {
    Invalid,
    Empty,
    Read(u64),
}

// Rule — A missing index admits only offset zero. A legacy cursor never addresses an indexed source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_offset_rule(cursor, index, result)))]
pub fn indexed_offset<T>(cursor: &OutputCursor, index: Option<&T>) -> IndexedOffset {
    let offset = match cursor {
        OutputCursor::Initial => 0,
        OutputCursor::Indexed(value) => *value,
        _ => return IndexedOffset::Invalid,
    };
    if index.is_some() {
        IndexedOffset::Read(offset)
    } else if offset == 0 {
        IndexedOffset::Empty
    } else {
        IndexedOffset::Invalid
    }
}

// Rule — A legacy source starts at zero or the supplied legacy offset only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_offset_rule(cursor, result)))]
pub fn legacy_offset(cursor: &OutputCursor) -> Option<usize> {
    match cursor {
        OutputCursor::Initial => Some(0),
        OutputCursor::Legacy(value) => Some(*value),
        _ => None,
    }
}

// Rule — A supplied retained cursor needs both the entire identifier and a successfully decoded offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_cursor_rule(field, result)))]
pub fn retained_cursor(field: Option<Option<(&[u8], Option<usize>)>>) -> bool {
    match field {
        None => true,
        Some(Some((id, Some(_)))) => retained_id(id),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CommandFault<B, F> {
    Budget(B),
    OwnerBudget(u64),
    LedgerPaused,
    LedgerCapacity,
    LedgerMissing,
    LedgerInvalid,
    LedgerKey,
    LedgerConflict,
    LedgerAborted,
    LedgerStale,
    LedgerRejected,
    LedgerFull,
    LedgerOther,
    InputPaused,
    InputCapacity,
    InputUnsupportedFunding,
    InputFunding(F),
    InputOther,
    ModelMismatch,
    Renew,
    Revoked,
    AuthorityUnavailable,
    AccessMissing,
    AccessForbidden,
    AccessUnsafeShare,
    AccessRevalidate,
    StoreMissing,
    StoreConflict,
    StoreCorrupt,
    StoreUnavailable,
    MembershipMissing,
    MembershipUnavailable,
    AccountDeletion,
    AccessOther,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum CommandProblem<B, F> {
    Capacity,
    Paused,
    UnsupportedFunding,
    Funding(F),
    Model,
    Input,
    Renew,
    Revoked,
    Missing,
    Forbidden,
    InvalidKey,
    Full,
    Budget(B),
    OwnerBudget(u64),
    KeyConflict,
    Rejected,
    Conflict,
    Unavailable,
}

// Rule — Preserve the original monetary evidence and distinguish permanent refusal from a retryable conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_problem_rule(fault, result)))]
pub fn command_problem<B, F>(fault: CommandFault<B, F>) -> CommandProblem<B, F> {
    use CommandFault::*;
    match fault {
        LedgerCapacity | InputCapacity => CommandProblem::Capacity,
        LedgerPaused | InputPaused => CommandProblem::Paused,
        InputUnsupportedFunding => CommandProblem::UnsupportedFunding,
        InputFunding(reason) => CommandProblem::Funding(reason),
        ModelMismatch => CommandProblem::Model,
        InputOther => CommandProblem::Input,
        Renew => CommandProblem::Renew,
        Revoked => CommandProblem::Revoked,
        LedgerMissing | StoreMissing | AccessMissing | MembershipMissing => CommandProblem::Missing,
        AccessForbidden | AccessUnsafeShare => CommandProblem::Forbidden,
        LedgerInvalid => CommandProblem::InvalidKey,
        LedgerFull => CommandProblem::Full,
        Budget(reason) => CommandProblem::Budget(reason),
        OwnerBudget(reset) => CommandProblem::OwnerBudget(reset),
        LedgerKey => CommandProblem::KeyConflict,
        LedgerRejected => CommandProblem::Rejected,
        LedgerConflict | LedgerAborted | LedgerStale => CommandProblem::Conflict,
        _ => CommandProblem::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum QueuedProblem {
    Forward,
    Conflict,
    Invalid,
}

// Rule — Funding failures retain their public path even when the queue rejects ordinary input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_problem_rule(fault, result)))]
pub fn queued_problem<B, F>(fault: CommandFault<B, F>) -> QueuedProblem {
    use CommandFault::*;
    match fault {
        LedgerConflict | LedgerAborted | LedgerRejected | LedgerStale => QueuedProblem::Conflict,
        LedgerInvalid | InputPaused | InputCapacity | InputOther => QueuedProblem::Invalid,
        _ => QueuedProblem::Forward,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CommandEvidence {
    Ledger(&'static str),
    Unavailable,
    Renewal,
    Revoked,
    StoreConflict,
    StoreCorrupt,
    StoreUnavailable,
    MembershipUnavailable,
    Revalidation,
    Deletion,
    Access,
    Input,
    Model,
}

// Rule — Keep the closed command diagnosis private and retain the ledger's own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_evidence_rule(fault, result)))]
pub fn command_evidence(fault: CommandEvidence) -> &'static str {
    match fault {
        CommandEvidence::Ledger(code) => code,
        CommandEvidence::Unavailable => "command_authority_unavailable",
        CommandEvidence::Renewal => "session_renewal_required",
        CommandEvidence::Revoked => "command_authority_revoked",
        CommandEvidence::StoreConflict => "resource_snapshot_conflict",
        CommandEvidence::StoreCorrupt => "resource_snapshot_corrupt",
        CommandEvidence::StoreUnavailable => "resource_store_unavailable",
        CommandEvidence::MembershipUnavailable => "membership_unavailable",
        CommandEvidence::Revalidation => "revalidation_required",
        CommandEvidence::Deletion => "account_deletion_in_progress",
        CommandEvidence::Access => "resource_access_refused",
        CommandEvidence::Input => "input_refused",
        CommandEvidence::Model => "model_mismatch",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FundingFault {
    Forbidden,
    Unsupported,
    Insufficient,
    Unavailable,
    Expired,
    BindingChanged,
    NoReservation,
    CheckpointChanged,
    ReconciliationRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum FundingResponse {
    Forbidden,
    Final,
}

// Rule — A funding refusal never authorizes resending the original request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_response_rule(fault, result)))]
pub fn funding_response(fault: FundingFault) -> FundingResponse {
    if matches!(fault, FundingFault::Forbidden) {
        FundingResponse::Forbidden
    } else {
        FundingResponse::Final
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum QueueOperation {
    Edit,
    Cancellation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum QueueFault<T> {
    Admission(T),
    NotAdmitted,
    OwnerRequired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum QueueResponse<T> {
    Admission(T),
    NotAdmitted,
    OwnerHandoff,
    Unavailable,
}

// Rule — Only a cancellation can request owner routing. An edit reports ledger unavailability instead.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_response_rule(operation, fault, result)))]
pub fn queue_response<T>(operation: QueueOperation, fault: QueueFault<T>) -> QueueResponse<T> {
    match fault {
        QueueFault::Admission(value) => QueueResponse::Admission(value),
        QueueFault::NotAdmitted => QueueResponse::NotAdmitted,
        QueueFault::OwnerRequired => match operation {
            QueueOperation::Cancellation => QueueResponse::OwnerHandoff,
            QueueOperation::Edit => QueueResponse::Unavailable,
        },
    }
}

// Rule — Record an authority refusal distinctly from an unavailable or missing retained context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_status_rule(status, result)))]
pub fn context_status(status: u16) -> (&'static str, &'static str) {
    match status {
        200..=299 => ("completed", "retained"),
        404 => ("error", "not_found"),
        401 | 403 => ("error", "authority_refusal"),
        _ => ("error", "unavailable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ContextSetup<T> {
    Found(T),
    Absent,
    Forbidden,
    Failed,
}

// Rule — A missing optional setup is a completed read. Only a forbidden lookup is an authority refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_setup_rule(setup, result)))]
pub fn context_setup<T>(setup: ContextSetup<T>) -> (&'static str, &'static str) {
    match setup {
        ContextSetup::Found(_) => ("completed", "retained"),
        ContextSetup::Absent => ("completed", "absent"),
        ContextSetup::Forbidden => ("error", "authority_refusal"),
        ContextSetup::Failed => ("error", "unavailable"),
    }
}

// Rule — Startup diagnostics never disclose an earlier reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_reason_rule(outcome, reason, result)))]
pub fn context_reason(outcome: &str, reason: &'static str) -> &'static str {
    if outcome == "started" { "none" } else { reason }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedRead {
    Opening { count: u64, more: bool },
    Output(u64),
    Terminal,
    Idle,
    Finished,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct IndexedWindow {
    pub last: u64,
    pub read: IndexedRead,
}

// Rule — Reserve one opening frame and a second for a bound turn. Only a completed response has a terminal frame.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_window_rule(index, terminal, next, result)))]
pub fn indexed_window(index: Option<u64>, terminal: bool, next: u64) -> Option<IndexedWindow> {
    let opening = if index.is_some() { 2u64 } else { 1u64 };
    let count = index.unwrap_or(0);
    let end = opening.checked_add(count)?;
    let last = if terminal { end } else { end - 1 };
    if next > last.checked_add(1)? {
        return None;
    }
    let read = if next < opening {
        IndexedRead::Opening { count: opening, more: terminal || count > 0 }
    } else if next < end {
        IndexedRead::Output(next - opening)
    } else if !terminal {
        IndexedRead::Idle
    } else if next == end {
        IndexedRead::Terminal
    } else {
        IndexedRead::Finished
    };
    Some(IndexedWindow { last, read })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedCharge {
    Include(usize),
    TooLarge,
    Next,
}

// Rule — An oversized event requires pagination. A fitting event that would overflow the current page remains unreleased.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_charge_rule(used, size, limit, result)))]
pub fn indexed_charge(used: usize, size: usize, limit: usize) -> IndexedCharge {
    if size > limit { return IndexedCharge::TooLarge; }
    if used > limit - size { return IndexedCharge::Next; }
    IndexedCharge::Include(used + size)
}

// Rule — An empty indexed page has no continuation. Only a delivered sequence below the last frame continues.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_more_rule(sequence, last, result)))]
pub fn indexed_more(sequence: Option<u64>, last: u64) -> bool {
    matches!(sequence, Some(n) if n < last)
}

// Rule — The next durable event must be at or before the total output count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_seek_rule(offset, total, result)))]
pub fn indexed_seek(offset: u64, total: u64) -> bool {
    offset <= total
}

// Rule — Select a point in a nonempty half-open interval without overflowing the upper bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_midpoint_rule(low, high, result)))]
pub fn indexed_midpoint(low: u64, high: u64) -> Option<u64> {
    if low >= high { return None; }
    Some(low + (high - low) / 2)
}

// Rule — Advance past a certified point only when all its events are at or below the requested offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_probe_rule(low, high, point, offset, count, result)))]
pub fn indexed_probe(low: u64, high: u64, point: u64, offset: u64, count: u64) -> Option<(u64,u64)> {
    if point < low || point >= high { return None; }
    if count <= offset { Some((point + 1, high)) } else { Some((low, point)) }
}

// Rule — The count includes the one open message when there are outstanding bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_messages_rule(messages, bytes, result)))]
pub fn indexed_messages(messages: u64, bytes: u32) -> Option<u64> {
    if bytes == 0 { Some(messages) } else { messages.checked_add(1) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum HiddenRow {
    Visible,
    VerifyAndFinish,
    VerifyAndSeek,
}

// Rule — A hidden change must be verified even when the last visible message has already been reached.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hidden_row_rule(before, after, total, result)))]
pub fn hidden_row(before: u64, after: u64, total: u64) -> HiddenRow {
    if after > before { HiddenRow::Visible }
    else if before == total { HiddenRow::VerifyAndFinish }
    else { HiddenRow::VerifyAndSeek }
}

// Rule — A visible message must carry the requested ordinal and advance the count by exactly one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_message_rule(ordinal, observed, after, result)))]
pub fn indexed_message(ordinal: u64, observed: Option<u64>, after: u64) -> bool {
    observed == Some(ordinal) && ordinal.checked_add(1) == Some(after)
}

// Rule — A seek result must actually cross the message position and carry that position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_seek_rule(ordinal, observed, after, result)))]
pub fn message_seek(ordinal: u64, observed: Option<u64>, after: u64) -> bool {
    observed == Some(ordinal) && after > ordinal
}

// Rule — When indexed deltas exist, skip unchanged item counts only for a reader that can see tools.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures change_seek_rule(includes_tools, deltas, before, after, result)))]
pub fn change_seek(includes_tools: bool, deltas: u64, before: u64, after: u64) -> bool {
    includes_tools && deltas != 0 && before == after
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum ChangeRead {
    ValidateTool,
    Include,
    Verify,
    Skip,
}

// Rule — A hidden tool must be validated before any item can be disclosed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures change_read_rule(includes_tools, tool, before, after, result)))]
pub fn change_read<T>(includes_tools: bool, tool: Option<&T>, before: u64, after: u64) -> ChangeRead {
    if !includes_tools && tool.is_some() { ChangeRead::ValidateTool }
    else if after > before { ChangeRead::Include }
    else if !includes_tools { ChangeRead::Verify }
    else { ChangeRead::Skip }
}

// Rule — A complete projection must strictly advance on every page that promises a continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_advance_rule(from, next, more, result)))]
pub fn indexed_advance(from: u64, next: u64, more: bool) -> Result<Option<u64>, ()> {
    if !more { Ok(None) }
    else if next > from { Ok(Some(next)) }
    else { Err(()) }
}

// Rule — Charge the serialized item plus its separator before accepting the full response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_bytes_rule(bytes, size, limit, result)))]
pub fn indexed_bytes(bytes: usize, size: usize, limit: usize) -> Result<Option<usize>, ()> {
    let total = bytes.checked_add(size).ok_or(())?.checked_add(1).ok_or(())?;
    if total > limit { Ok(None) } else { Ok(Some(total)) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IndexedTool<'a> {
    pub call: &'a str,
    pub turn: u64,
    pub item: u64,
    pub start: u64,
    pub output: Option<u64>,
    pub terminal: Option<u64>,
}

// Rule — Recheck the current tool's source points when any stored coordinate changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_tool_changed_rule(old, new, result)))]
pub fn indexed_tool_changed(old: IndexedTool<'_>, new: IndexedTool<'_>) -> bool {
    old.call != new.call || old.turn != new.turn || old.item != new.item || old.start != new.start
        || old.output != new.output || old.terminal != new.terminal
}

// Rule — Only the change at the original start requires a lookup of the current tool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_tool_start_rule(start, source, result)))]
pub fn indexed_tool_start(start: u64, source: u64) -> bool {
    start == source
}

// Rule — A terminal tool change removes precisely the two opening events, and only at the certified terminal position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_tool_cut_rule(start, terminal, source, count, result)))]
pub fn indexed_tool_cut(start: u64, terminal: Option<u64>, source: u64, count: usize) -> Option<usize> {
    if start == source { Some(0) }
    else if terminal == Some(source) && count >= 2 { Some(2) }
    else { None }
}

// Rule — The projected events must cover exactly the difference in certified counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_events_rule(before, after, projected, result)))]
pub fn indexed_events(before: u64, after: u64, projected: usize) -> bool {
    after.checked_sub(before) == Some(projected as u64)
}

// Rule — The first output frame follows the two opening events.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_frame_number_rule(before, offset, result)))]
pub fn indexed_frame_number(before: u64, offset: usize) -> Option<u64> {
    let base = before.checked_add(2)?;
    base.checked_add(offset as u64)
}

// Rule — A recovered final message must belong to the same item and close an open text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_final_item_rule(original, recovered, bytes, result)))]
pub fn indexed_final_item(original: u64, recovered: u64, bytes: u32) -> bool {
    original == recovered && bytes != 0
}

// Rule — Use the visible message ordinal whenever the reader cannot see tools.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visible_ordinal_rule(tools, item, message, result)))]
pub fn visible_ordinal(tools: bool, item: u64, message: u64) -> u64 {
    if tools { item } else { message }
}

// Rule — A projected item must be unique.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_unique_rule(count, result)))]
pub fn indexed_unique(count: usize) -> bool {
    count == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub struct IndexedMetadata {
    pub unknown_model: bool,
    pub lost: Option<u64>,
}

// Rule — A missing model is unknown only on an unrecorded legacy model. A terminal gap keeps the exact loss count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_metadata_rule(model, legacy, lost, terminal, result)))]
pub fn indexed_metadata<T>(model: Option<&T>, legacy: bool, lost: u64, terminal: Option<u64>) -> IndexedMetadata {
    IndexedMetadata {
        unknown_model: model.is_none() && !legacy,
        lost: if terminal.is_some() && lost > 0 { Some(lost) } else { None },
    }
}

// Rule — A single tool or text change is identified from its stored source and the actual delta counts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_delta_rule(before, after, result)))]
pub fn indexed_delta(before: u64, after: u64) -> bool {
    after > before
}

// Rule — A delta begins a new message only at its zero byte offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_start_rule(offset, result)))]
pub fn indexed_start(offset: u32) -> bool {
    offset == 0
}

// Rule — A terminal event may be sent only after a complete response fits the page limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_terminal_rule(bytes, limit, result)))]
pub fn indexed_terminal(bytes: Option<usize>, limit: usize) -> bool {
    matches!(bytes, Some(n) if n <= limit)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum IndexedStatus {
    Queued,
    InProgress,
    Completed,
    Failed,
    Incomplete,
}

// Rule — Only a completed or failed response has its dedicated event name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_kind_rule(status, result)))]
pub fn indexed_kind(status: IndexedStatus) -> &'static str {
    match status {
        IndexedStatus::Completed => "response.completed",
        IndexedStatus::Failed => "response.failed",
        _ => "response.incomplete",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum OutputDelta {
    Open,
    Append(usize),
    Ignore,
}

// Rule — A zero offset opens an item. A later delta belongs only to a currently open item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures output_delta_rule(offset, position, result)))]
pub fn output_delta(offset: u32, position: Option<usize>) -> OutputDelta {
    if offset == 0 { return OutputDelta::Open; }
    match position {
        Some(index) => OutputDelta::Append(index),
        None => OutputDelta::Ignore,
    }
}

// Rule — A call that already has an output item cannot create another.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_open_rule(existing, result)))]
pub fn tool_open(existing: Option<&usize>) -> bool {
    existing.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub struct ToolClosure {
    pub status: &'static str,
    pub kind: &'static str,
}

// Rule — Only an in-progress item can emit a completion or failure event, exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_closure_rule(current, updated, result)))]
pub fn tool_closure(current: &str, updated: &str) -> Option<ToolClosure> {
    if current != "in_progress" { return None; }
    if updated == "completed" {
        Some(ToolClosure { status: "completed", kind: "response.mcp_call.completed" })
    } else if updated == "failed" {
        Some(ToolClosure { status: "failed", kind: "response.mcp_call.failed" })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum MessageFinish {
    Close(usize),
    Standalone { delta: bool },
}

// Rule — An open message closes at its original item. Only a nonempty standalone message emits a delta.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures message_finish_rule(position, text, result)))]
pub fn message_finish(position: Option<usize>, text: &str) -> MessageFinish {
    match position {
        Some(index) => MessageFinish::Close(index),
        None => MessageFinish::Standalone { delta: !text.is_empty() },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConversationRow {
    Turn(u64),
    Owner,
    Agent,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum ConversationItem {
    Reset(u64),
    User,
    Assistant { turn: u64, index: usize },
    Skip,
}

// Rule — Retain the exact turn and output ordinal for assistant messages and omit every other row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_item_rule(row, turn, index, result)))]
pub fn conversation_item(row: ConversationRow, turn: u64, index: usize) -> ConversationItem {
    match row {
        ConversationRow::Turn(sequence) => ConversationItem::Reset(sequence),
        ConversationRow::Owner => ConversationItem::User,
        ConversationRow::Agent => ConversationItem::Assistant { turn, index },
        ConversationRow::Other => ConversationItem::Skip,
    }
}

// Rule — Require the same Agent, a response identifier and a decoded admission date.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_origin_rule(agent, observed, response, admitted, result)))]
pub fn projection_origin<'a, T>(
    agent: &str, observed: &str, response: Option<&'a T>, admitted: Option<u64>,
) -> Option<(&'a T, u64)> {
    if agent != observed { return None; }
    Some((response?, admitted?))
}

// Rule — A turn starts only at the matching sequence and with a matching declared turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_turn_rule(turn, sequence, declared, result)))]
pub fn projection_turn(turn: u64, sequence: u64, declared: Option<u64>) -> bool {
    sequence == turn && declared == Some(turn)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TurnEvidence {
    Started,
    PreWrite(u64),
    Usage(u64, u64),
    Updated(Option<u64>, u64, u64),
    Gap(u64),
    Completed(u64),
    Failed(u64),
    Interrupted(u64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TurnEffect {
    Stop,
    Remember,
    Usage { input: u64, output: u64, total: u64 },
    Gap(u64),
    Completed,
    Failed,
    Interrupted,
    Ignore,
}

// Rule — Stop at the next turn, apply only matching terminal evidence and count losses only while active.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_effect_rule(turn, active, lost, evidence, result)))]
pub fn turn_effect(turn: u64, active: bool, lost: u64, evidence: TurnEvidence) -> TurnEffect {
    match evidence {
        TurnEvidence::Started => TurnEffect::Stop,
        TurnEvidence::PreWrite(sequence) if sequence.checked_add(1) == Some(turn) => TurnEffect::Remember,
        TurnEvidence::Usage(input, output) => TurnEffect::Usage { input, output, total: input.saturating_add(output) },
        TurnEvidence::Updated(Some(observed), input, output) if observed == turn => {
            TurnEffect::Usage { input, output, total: input.saturating_add(output) }
        }
        TurnEvidence::Gap(frames) if active => TurnEffect::Gap(lost.saturating_add(frames)),
        TurnEvidence::Completed(observed) if observed == turn => TurnEffect::Completed,
        TurnEvidence::Failed(observed) if observed == turn => TurnEffect::Failed,
        TurnEvidence::Interrupted(observed) if observed == turn => TurnEffect::Interrupted,
        _ => TurnEffect::Ignore,
    }
}

// Rule — A completed turn with lost output exposes the exact accumulated loss.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures turn_loss_rule(active, lost, result)))]
pub fn turn_loss(active: bool, lost: u64) -> Option<u64> {
    if !active && lost != 0 { Some(lost) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DeferredEvidence<'a> {
    pub detail: Option<&'a str>,
    pub prewrite: Option<(u64, &'a str)>,
    pub at: &'a str,
    pub sequence: u64,
    pub class: &'a str,
}

// Rule — Requeue only the exact adjacent deferred failure for a command that has yet to finish.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deferred_projection_rule(expected, terminal, observed, result)))]
pub fn deferred_projection(expected: Option<&str>, terminal: bool, observed: DeferredEvidence<'_>) -> bool {
    let Some(expected) = expected else { return false; };
    let Some(detail) = observed.detail else { return false; };
    let Some((sequence, at)) = observed.prewrite else { return false; };
    !terminal && observed.class == "input_authority_unavailable_before_write"
        && expected == detail && sequence.checked_add(1) == Some(observed.sequence) && at == observed.at
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecordedStatus {
    Queued,
    InProgress,
    WaitingAction,
    Completed,
    Failed,
    Cancelled,
}

// Rule — A waiting command is still in progress. Only cancellation creates an interrupted response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_status_rule(status, result)))]
pub fn projected_status(status: RecordedStatus) -> IndexedStatus {
    match status {
        RecordedStatus::Queued => IndexedStatus::Queued,
        RecordedStatus::InProgress | RecordedStatus::WaitingAction => IndexedStatus::InProgress,
        RecordedStatus::Completed => IndexedStatus::Completed,
        RecordedStatus::Failed => IndexedStatus::Failed,
        RecordedStatus::Cancelled => IndexedStatus::Incomplete,
    }
}

// Rule — Only the three final response states can publish a terminal event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_terminal_rule(status, result)))]
pub fn projected_terminal(status: IndexedStatus) -> bool {
    matches!(status, IndexedStatus::Completed | IndexedStatus::Failed | IndexedStatus::Incomplete)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProjectedFailure {
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    CredentialSetupRequired,
    ConnectionsRequired,
    ExecutionFailed,
}

// Rule — Preserve the response failure code and conceal the two retained prerequisite details.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_failure_rule(code, result)))]
pub fn projected_failure(code: ProjectedFailure) -> &'static str {
    match code {
        ProjectedFailure::OwnerBudgetExhausted => "owner_budget_exhausted",
        ProjectedFailure::TurnBudgetExhausted => "turn_budget_exhausted",
        ProjectedFailure::BudgetUnavailable => "budget_unavailable",
        ProjectedFailure::PlatformBudgetExhausted => "platform_budget_exhausted",
        ProjectedFailure::SessionCapacityUnavailable => "session_capacity_unavailable",
        ProjectedFailure::QueueTimeout => "agent_command_queue_timeout",
        ProjectedFailure::SandboxReviveTimeout => "sandbox_revive_timeout",
        ProjectedFailure::AuthorityRevoked => "agent_command_authority_revoked",
        ProjectedFailure::AuthorityUnavailable => "agent_command_authority_unavailable",
        ProjectedFailure::AgentUnavailable => "agent_unavailable",
        ProjectedFailure::TargetTurnChanged => "target_turn_changed",
        ProjectedFailure::RuntimeUnavailable => "runtime_unavailable",
        ProjectedFailure::RuntimeLost => "runtime_lost",
        ProjectedFailure::CredentialSetupRequired
        | ProjectedFailure::ConnectionsRequired
        | ProjectedFailure::ExecutionFailed => "agent_command_execution_failed",
    }
}

// Rule — Only session capacity replaces ordinary budget or generic failure guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_guidance_rule(code, capacity, budget, result)))]
pub fn projected_guidance(code: ProjectedFailure, capacity: &'static str, budget: Option<&'static str>) -> &'static str {
    if matches!(code, ProjectedFailure::SessionCapacityUnavailable) {
        capacity
    } else {
        budget.unwrap_or("The admitted Agent command could not complete.")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ControlFailure<B, F> {
    ExternalApproval,
    Busy,
    Command(CommandFault<B, F>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum ControlProblem {
    ExternalApproval,
    Busy,
    Invalid,
    Conflict,
    Forward,
}

// Rule — A pending approval needs an external caller. A busy control alone selects the control retry response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_problem_rule(failure, result)))]
pub fn control_problem<B, F>(failure: ControlFailure<B, F>) -> ControlProblem {
    match failure {
        ControlFailure::ExternalApproval => ControlProblem::ExternalApproval,
        ControlFailure::Busy => ControlProblem::Busy,
        ControlFailure::Command(fault) => match queued_problem(fault) {
            QueuedProblem::Invalid => ControlProblem::Invalid,
            QueuedProblem::Conflict => ControlProblem::Conflict,
            QueuedProblem::Forward => ControlProblem::Forward,
        },
    }
}

// Rule — A forbidden status is concealed for SDK cancellation. Other failures retain their original status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cancel_conceal_rule(status, result)))]
pub fn cancel_conceal(status: u16) -> bool {
    status == 403
}

// Rule — An authenticated caller is required before advertising the control endpoints.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capabilities_access_rule(caller, result)))]
pub fn capabilities_access<T>(caller: Option<&T>) -> bool {
    caller.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ControlStatus {
    QueueTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
}

// Rule — Retain the predecessor command status while keeping precise refusal codes on the response itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_status_rule(failure, result)))]
pub fn control_status(failure: ProjectedFailure) -> ControlStatus {
    match failure {
        ProjectedFailure::QueueTimeout => ControlStatus::QueueTimeout,
        ProjectedFailure::AuthorityRevoked => ControlStatus::AuthorityRevoked,
        ProjectedFailure::AuthorityUnavailable => ControlStatus::AuthorityUnavailable,
        ProjectedFailure::CredentialSetupRequired => ControlStatus::CredentialSetupRequired,
        ProjectedFailure::ConnectionsRequired => ControlStatus::ConnectionsRequired,
        ProjectedFailure::AgentUnavailable => ControlStatus::AgentUnavailable,
        ProjectedFailure::TargetTurnChanged => ControlStatus::TargetTurnChanged,
        ProjectedFailure::RuntimeUnavailable | ProjectedFailure::SandboxReviveTimeout => ControlStatus::RuntimeUnavailable,
        ProjectedFailure::RuntimeLost => ControlStatus::RuntimeLost,
        _ => ControlStatus::ExecutionFailed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TargetedFailure<T> {
    Capability,
    Stale,
    Admission(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TargetedReply<T> {
    Unsupported,
    NotAdmitted,
    Admission(T),
}

// Rule — Keep permanent stale intent distinct from an unsupported capability and preserve the original admission error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures targeted_reply_rule(value, result)))]
pub fn targeted_reply<T>(value: TargetedFailure<T>) -> TargetedReply<T> {
    match value {
        TargetedFailure::Capability => TargetedReply::Unsupported,
        TargetedFailure::Stale => TargetedReply::NotAdmitted,
        TargetedFailure::Admission(error) => TargetedReply::Admission(error),
    }
}

// Rule — A run may forward only the original answer context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_props_rule(props, result)))]
pub fn run_props(props: Option<&[&str]>) -> bool {
    let Some(keys) = props else { return false; };
    keys.is_empty() || (keys.len() == 1 && keys[0] == "answerContext")
}

// Rule — Read only the last user message, even when that message has no content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_user_rule(roles@, result)))]
pub fn run_user(roles: &[&str]) -> Option<usize> {
    let mut i = roles.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= roles.len(),
            forall|j: int| i <= j < roles.len() ==> #[trigger] roles@[j]@ != "user"@,
        decreases i
    ))]
    while i > 0 {
        i -= 1;
        if roles[i] == "user" { return Some(i); }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum RunInput<'a> {
    Invalid,
    Missing,
    Message(&'a str),
    Approval,
}

// Rule — A valid run has one approval answer or a nonblank final user prompt, with a bounded optional run ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_input_rule(id, answers, prompt, result)))]
pub fn run_input<'a>(id: Option<&str>, answers: usize, prompt: Option<&'a str>) -> RunInput<'a> {
    if let Some(id) = id {
        if id.as_bytes().len() > 128 || response_nonblank(Some(id)).is_none() { return RunInput::Invalid; }
    }
    if answers > 1 { return RunInput::Invalid; }
    if answers == 1 { return RunInput::Approval; }
    match response_nonblank(prompt) {
        Some(text) => RunInput::Message(text),
        None => RunInput::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum RunApproval {
    Allow,
    Abort,
    Deny,
}

// Rule — Only a resolved answer with an explicit allow or abort can override the default denial.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_approval_rule(status, decision, result)))]
pub fn run_approval(status: Option<&str>, decision: Option<&str>) -> RunApproval {
    if let Some(status) = status {
        if status == "resolved" {
            if let Some(decision) = decision {
                if decision == "allow" { return RunApproval::Allow; }
                if decision == "abort" { return RunApproval::Abort; }
            }
        }
    }
    RunApproval::Deny
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RunCommand {
    Message,
    Approval,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum RunWatch {
    Message,
    AuthorizedApproval,
    Control,
}

// Rule — Only approval answers must pass the additional origin check before opening a control watch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_watch_rule(command, result)))]
pub fn run_watch(command: RunCommand) -> RunWatch {
    match command {
        RunCommand::Message => RunWatch::Message,
        RunCommand::Approval => RunWatch::AuthorizedApproval,
        RunCommand::Other => RunWatch::Control,
    }
}

// Rule — A message starts before its original turn. Controls resume after the actual operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_cursor_rule(command, turn, operation, result)))]
pub fn run_cursor(command: RunCommand, turn: u64, operation: u64) -> u64 {
    if matches!(command, RunCommand::Message) { turn.saturating_sub(1) } else { operation }
}

// Rule — Receipt recovery accepts only the original message command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_receipt_rule(command, result)))]
pub fn run_receipt(command: RunCommand) -> bool {
    matches!(command, RunCommand::Message)
}

// Rule — The receipt path requires a supplied idempotency key before decoding any submission fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_receipt_key_rule(header, result)))]
pub fn run_receipt_key<T>(header: Option<&T>) -> bool {
    header.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RunReadFailure {
    Forbidden,
    Missing,
    Access,
    StoreMissing,
    StoreConflict,
    MembershipMissing,
    InvalidEvidence,
    Other,
}

// Rule — A withdrawn or missing authority must stop durable and live delivery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures run_authority_lost_rule(fault, result)))]
pub fn run_authority_lost(fault: RunReadFailure) -> bool {
    !matches!(fault, RunReadFailure::Other)
}

// Rule — Only completed and failed tool starts carry a terminal status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_tool_start_rule(status, result)))]
pub fn agui_tool_start(status: &str) -> bool {
    status == "completed" || status == "failed"
}

// Rule — An owner override changes the owner title, while all other title sources update the ordinary title.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_title_rule(source, result)))]
pub fn agui_title(source: &str) -> &'static str {
    if source == "owner_override" { "/ownerTitle" } else { "/title" }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AguiEnding {
    Completed,
    Failed,
    Interrupted,
    Approval,
    Stopped,
    Deleted,
    Other,
}

// Rule — A run ends on a terminal turn, approval pause, Agent stop or deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_ending_rule(kind, result)))]
pub fn agui_ending(kind: AguiEnding) -> bool {
    !matches!(kind, AguiEnding::Other)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AguiLiveKind {
    Message,
    Thought,
}

// Rule — Keep live message and reasoning content distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_live_kind_rule(kind, result)))]
pub fn agui_live_kind(kind: AguiLiveKind) -> &'static str {
    match kind {
        AguiLiveKind::Message => "TEXT_MESSAGE_CONTENT",
        AguiLiveKind::Thought => "REASONING_MESSAGE_CONTENT",
    }
}

// Rule — The last frame of an event is the only frame carrying its original durable sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_frame_position_rule(count, sequence, result)))]
pub fn agui_frame_position(count: usize, sequence: u64) -> Option<(usize,u64)> {
    Some((count.checked_sub(1)?, sequence))
}

// Rule — Advertise live frames and reasoning content together from the same recorder state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agui_features_rule(live, result)))]
pub fn agui_features(live: bool) -> (bool, bool) {
    (live, live)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyRead<T> {
    Query,
    Missing,
    Cursor,
    Full(T),
    Page(T, u64),
}

// Rule — Reject unsupported options before resolving the requested Agent and its exclusive output cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_read_rule(stream, starting_after, include, id, paged, after, result)))]
pub fn legacy_read<T>(
    stream: Option<bool>, starting_after: Option<u64>, include: Option<&str>,
    id: Option<T>, paged: Option<bool>, after: Option<u64>,
) -> LegacyRead<T> {
    if stream.is_some() || starting_after.is_some() || include.is_some() {
        return LegacyRead::Query;
    }
    let Some(id) = id else { return LegacyRead::Missing; };
    if paged == Some(true) { return LegacyRead::Page(id, after.unwrap_or(0)); }
    if after.is_some() { LegacyRead::Cursor } else { LegacyRead::Full(id) }
}

// Rule — The subject and the complete ordered capability set must agree before a resource-scoped read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_caller_rule(subject, capabilities@, observed, grants@, result)))]
pub fn legacy_caller(subject: &str, capabilities: &[u8], observed: &str, grants: &[u8]) -> bool {
    if subject != observed || capabilities.len() != grants.len() { return false; }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= capabilities.len() == grants.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] capabilities@[j] == grants@[j],
        decreases capabilities.len() - i
    ))]
    while i < capabilities.len() {
        if capabilities[i] != grants[i] { return false; }
        i += 1;
    }
    true
}

// Rule — The indexed reader validates both identities before projecting any stored source row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_source_rule(agent, turn, seen, declared, result)))]
pub fn legacy_source(agent: &str, turn: u64, seen: &str, declared: Option<u64>) -> bool {
    declared == Some(turn) && agent == seen
}

// Rule — An indexed page returns at most the first available message and requires a request of one to eight.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_message_page_rule(from, messages, limit, result)))]
pub fn legacy_message_page(from: u64, messages: u64, limit: u16) -> Option<u64> {
    if from > messages || limit == 0 || limit > 8 { return None; }
    Some(if from == messages { from } else { from + 1 })
}

// Rule — Only the first output item uses the unsuffixed message identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_suffix_rule(index, result)))]
pub fn legacy_suffix(index: usize) -> Option<usize> {
    if index == 0 { None } else { Some(index) }
}

// Rule — An incomplete projection cannot cross a later turn without a matching terminal event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_turn_visible_rule(next, active, result)))]
pub fn legacy_turn_visible(next: Option<usize>, active: bool) -> bool {
    next.is_none() || !active
}

// Rule — Unsupported fields are checked in the original priority order, with unknown fields last.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_priority_rule(key, result)))]
pub fn legacy_priority(key: &str) -> u8 {
    if key == "instructions" { 0 }
    else if key == "reasoning" { 1 }
    else if key == "tools" { 2 }
    else if key == "tool_choice" { 3 }
    else if key == "background" { 4 }
    else if key == "stream_options" { 5 }
    else if key == "starting_after" { 6 }
    else if key == "include" { 7 }
    else if key == "conversation" || key == "input" || key == "stream" || key == "metadata"
        || key == "previous_response_id" || key == "model" || key == "store" { 9 }
    else { 8 }
}

// Rule — Pick the first field of the strongest refusal category, with no rejection for a supported object.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_field_rule(keys@, result)))]
pub fn legacy_field(keys: &[&str]) -> Option<(usize, u8)> {
    let mut selected = None;
    let mut priority = 9u8;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= keys.len(),
            priority <= 9,
            selected is None ==> priority == 9,
            selected is Some ==> selected->Some_0.0 < i && selected->Some_0.1 == priority && priority < 9
                && legacy_priority_rule(keys@[selected->Some_0.0 as int], priority),
            forall|j: int| 0 <= j < i ==> priority <= #[trigger] legacy_rank(keys@[j]),
            forall|j: int| 0 <= j < i && selected is Some && j < selected->Some_0.0 ==> priority < #[trigger] legacy_rank(keys@[j]),
        decreases keys.len() - i
    ))]
    while i < keys.len() {
        let rank = legacy_priority(keys[i]);
        if rank < priority {
            selected = Some((i, rank));
            priority = rank;
        }
        i += 1;
    }
    selected
}

// Rule — A supplied previous response must resolve to the same conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_previous_rule(conversation, supplied, result)))]
pub fn legacy_previous(conversation: &str, supplied: Option<Option<(&str, u64)>>) -> Result<Option<u64>, ()> {
    match supplied {
        None => Ok(None),
        Some(Some((agent, turn))) if agent == conversation => Ok(Some(turn)),
        _ => Err(()),
    }
}

// Rule — A conversation override must name an owned resource and have a nonblank, bounded identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_override_rule(key, id, result)))]
pub fn legacy_override(key: &str, id: &str) -> bool {
    if key != "agent_profile" && key != "workspace" && key != "sandbox" { return false; }
    if id.as_bytes().len() > 128 || response_nonblank(Some(id)).is_none() { return false; }
    let control = id.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == ((character as u32) < 32 || 127 <= character as u32 <= 159)))]
        |character: char| (character as u32) < 32 || (127..=159).contains(&(character as u32)),
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(control == exists|i: int| 0 <= i < id@.len() &&
            ((#[trigger] id@[i] as u32) < 32 || 127 <= id@[i] as u32 <= 159));
    }
    !control
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum LegacyToolRow {
    Update,
    Report,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyToolAction {
    Patch(usize),
    Create,
    Ignore,
}

// Rule — Apply an update or report only to the tool in this turn. An unmatched update starts a new item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_tool_rule(row, slot, result)))]
pub fn legacy_tool(row: LegacyToolRow, slot: Option<&usize>) -> LegacyToolAction {
    match (row, slot) {
        (_, Some(index)) => LegacyToolAction::Patch(*index),
        (LegacyToolRow::Update, None) => LegacyToolAction::Create,
        (LegacyToolRow::Report, None) => LegacyToolAction::Ignore,
    }
}

// Rule — Only assistant output includes annotation and log-probability lists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_annotations_rule(role, result)))]
pub fn legacy_annotations(role: &str) -> bool {
    role == "assistant"
}

// Rule — Require a true stream flag, then validate a supplied model and the optional store flag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_options_rule(stream, model, store, result)))]
pub fn legacy_options(
    stream: Option<Option<bool>>,
    model: Option<Option<&str>>,
    store: Option<Option<bool>>,
) -> Result<(), ResponseOptionRefusal> {
    if !response_true_flag(stream, true) { return Err(ResponseOptionRefusal::Stream); }
    if response_model(model).is_err() { return Err(ResponseOptionRefusal::Model); }
    if !response_true_flag(store, false) { return Err(ResponseOptionRefusal::Store); }
    Ok(())
}

// Rule — One user message may contain one text part. A direct string is also valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_input_rule(decoded, result)))]
pub fn legacy_input(decoded: DecodedResponseInput<'_>) -> Option<&str> {
    let text = match decoded {
        DecodedResponseInput::Text(text) => text,
        DecodedResponseInput::Messages { count: 1, first: Some(message) } => {
            let expected = if message.kind.is_some() { 3usize } else { 2usize };
            if !user_message_input(message.role, message.kind, message.fields != expected) { return None; }
            match message.content {
                DecodedMessageText::Text(text) => text,
                DecodedMessageText::Parts(parts) if parts.len() == 1 => {
                    let part = parts[0];
                    if !input_text_kind(part.kind, part.fields != 2) { return None; }
                    part.text?
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    if responses_input_text(text) { Some(text) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyFeed {
    Deliver,
    Pagination,
    Close,
    Poll,
}

// Rule — Drain already-buffered frames before publishing a pagination error or closing the response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_feed_rule(count, pagination, ended, result)))]
pub fn legacy_feed(count: usize, pagination: bool, ended: bool) -> LegacyFeed {
    if count > 0 { LegacyFeed::Deliver }
    else if pagination { LegacyFeed::Pagination }
    else if ended { LegacyFeed::Close }
    else { LegacyFeed::Poll }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyStreamRow {
    Ignore,
    Stop,
    Count,
    Deliver,
    Message,
}

// Rule — Count earlier messages without delivering them twice, and stop at the first later turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_stream_row_rule(turn, cursor, seq, start, message, result)))]
pub fn legacy_stream_row(
    turn: u64, cursor: u64, seq: u64, start: Option<u64>, message: bool,
) -> LegacyStreamRow {
    if seq < turn { return LegacyStreamRow::Ignore; }
    if let Some(other) = start {
        if other != turn { return LegacyStreamRow::Stop; }
    }
    match (seq > cursor, message) {
        (true, true) => LegacyStreamRow::Message,
        (true, false) => LegacyStreamRow::Deliver,
        (false, true) => LegacyStreamRow::Count,
        (false, false) => LegacyStreamRow::Ignore,
    }
}

// Rule — Only a current fragment can be held. Old message text is discarded, while reasoning remains ephemeral.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_fragment_rule(header, turn, source, result)))]
pub fn legacy_fragment(header: LiveHeader<'_>, turn: u64, source: LiveSource<'_>) -> AguiFragment {
    if header.agent != source.agent || header.generation != Some(source.generation)
        || header.turn != Some(turn) || source.turn != turn {
        return AguiFragment::Ignore;
    }
    if source.after > header.head { return AguiFragment::Hold; }
    if current_live(header, source) { AguiFragment::Publish } else { AguiFragment::Ignore }
}

// Rule — Consume the longest valid UTF-8 prefix within the remaining byte budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_chunk_rule(bytes@, used, limit, result)))]
pub fn legacy_chunk(bytes: &[u8], used: usize, limit: usize) -> usize {
    let bound = limit.saturating_sub(used).min(bytes.len());
    let mut end = bound;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= bound <= bytes.len(),
            forall|i: int| end < i <= bound ==> !text_boundary(bytes@, i),
        decreases end
    ))]
    while end > 0 && end < bytes.len() && (128..192).contains(&bytes[end]) {
        end -= 1;
    }
    end
}

// Rule — Only an already-announced message at the same output ordinal can reuse its live item.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_live_slot_rule(announced, ordinal, count, live, next, result)))]
pub fn legacy_live_slot(announced: bool, ordinal: usize, count: usize, live: usize, next: usize) -> (bool, usize) {
    if announced && ordinal == count { (true, live) } else { (false, next) }
}

// Rule — A partially emitted message releases only a nonempty suffix of its durable text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_delta_rule(text@, prior@, result)))]
pub fn legacy_delta(text: &[u8], prior: &[u8]) -> Option<usize> {
    if prior.len() >= text.len() { return None; }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= prior.len() < text.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] prior@[j] == text@[j],
        decreases prior.len() - i
    ))]
    while i < prior.len() {
        if prior[i] != text[i] { return None; }
        i += 1;
    }
    Some(i)
}

// Rule — Only the first observation emits the ordered creation and progress events.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_opening_rule(announced, result)))]
pub fn legacy_opening(announced: bool) -> Option<(&'static str, &'static str)> {
    if announced { None } else { Some(("response.created", "response.in_progress")) }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyNext {
    PendingError,
    Overflow,
    Continue,
    Terminal,
    Live,
}

// Rule — Enforce the indexed budgets before completing the stream or polling live fragments.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_next_rule(indexed, tools, frames, pagination, more, status, result)))]
pub fn legacy_next(
    indexed: bool, tools: Option<usize>, frames: Option<usize>,
    pagination: bool, more: bool, status: IndexedStatus,
) -> LegacyNext {
    if indexed && (tools.is_none() || tools.unwrap() > 4 * 1024 * 1024
        || frames.is_none() || frames.unwrap() > 24 * 1024 * 1024) {
        return LegacyNext::Overflow;
    }
    if pagination { return LegacyNext::PendingError; }
    if more { return LegacyNext::Continue; }
    if matches!(status, IndexedStatus::Completed | IndexedStatus::Failed | IndexedStatus::Incomplete) {
        LegacyNext::Terminal
    } else {
        LegacyNext::Live
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum LegacyPoll {
    Immediate,
    Pause,
    Continue(usize),
    Yield,
}

// Rule — Yield after eight quiet indexed pages, pause at a quiet head and deliver queued output immediately.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_poll_rule(indexed, pending, more, quiet, result)))]
pub fn legacy_poll(indexed: bool, pending: usize, more: bool, quiet: usize) -> LegacyPoll {
    if pending != 0 { return LegacyPoll::Immediate; }
    if !more { return LegacyPoll::Pause; }
    if !indexed { return LegacyPoll::Immediate; }
    if quiet == 7 { LegacyPoll::Yield } else { LegacyPoll::Continue(quiet.saturating_add(1)) }
}

// Rule — The source position still advances when all rows on the indexed page were private.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_page_cursor_rule(before, observed, visible, result)))]
pub fn legacy_page_cursor(before: u64, observed: u64, visible: usize) -> u64 {
    if visible == 0 { observed } else { before }
}
