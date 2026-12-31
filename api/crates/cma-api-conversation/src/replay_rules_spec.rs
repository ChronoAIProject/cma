verus! {
    use vstd::string::StringSliceAdditionalSpecFns;

    pub open spec fn percent_triplet_at(bytes: Seq<u8>, index: int) -> bool {
        let following = |byte: u8| b'0' <= byte <= b'9' || b'A' <= byte <= b'F' || b'a' <= byte <= b'f';
        bytes[index] != b'%' ||
            (index + 2 < bytes.len() && following(bytes[index + 1]) && following(bytes[index + 2]))
    }

    pub open spec fn percent_encoding_rule(bytes: Seq<u8>) -> bool {
        forall|index: int| 0 <= index < bytes.len() ==> #[trigger] percent_triplet_at(bytes, index)
    }

    pub open spec fn agui_position(
        global: Option<u64>,
        turn: Option<u64>,
        local: Option<u64>,
        position: Option<(u64, Option<u64>)>,
    ) -> bool {
        match turn {
            None => position == if local.is_none() {
                Some((global.unwrap_or(0), None))
            } else {
                None
            },
            Some(turn_id) => {
                let first = turn_id as int - 1;
                match position {
                    Some((after, resolved_turn)) =>
                        resolved_turn == turn && first >= 0 && after >= first
                        && match global {
                            Some(cursor) => after == cursor,
                            None => after == first + local.unwrap_or(0),
                        }
                        && match local {
                            Some(cursor) => after == first + cursor,
                            None => true,
                        },
                    None => first < 0 || match (global, local) {
                        (Some(cursor), Some(offset)) => cursor != first + offset,
                        (Some(cursor), None) => cursor < first,
                        (None, offset) => first + offset.unwrap_or(0) > u64::MAX as int,
                    },
                }
            },
        }
    }

    pub open spec fn agui_resume(
        query_after: u64,
        turn: Option<u64>,
        header: Option<u64>,
        result: Option<u64>,
    ) -> bool {
        match result {
            Some(after) => after == header.unwrap_or(query_after)
                && match (header, turn) {
                    (Some(_), Some(turn_id)) => turn_id > 0 && after >= turn_id as int - 1,
                    _ => true,
                },
            None => match (header, turn) {
                (Some(after), Some(turn_id)) => turn_id == 0 || after < turn_id as int - 1,
                _ => false,
            },
        }
    }

    pub open spec fn event_cursor_rule(
        sequence: Option<u64>, head: u64, exact_incarnation: bool,
    ) -> Result<u64, CursorRefusal> {
        match sequence {
            None => Err(CursorRefusal::Malformed),
            Some(event) if exact_incarnation && event <= head => Ok(event),
            Some(_) if exact_incarnation => Err(CursorRefusal::BeyondHead),
            Some(_) => Err(CursorRefusal::WrongIncarnation),
        }
    }

    pub open spec fn page_cursor_rule(
        after: Option<u64>, through: Option<u64>, head: u64, exact_incarnation: bool,
    ) -> Result<(u64, u64), CursorRefusal> {
        match (after, through) {
            (Some(start), Some(end)) => {
                if exact_incarnation && start < end && end <= head {
                    Ok((end, start))
                } else if exact_incarnation && start < end {
                    Err(CursorRefusal::BeyondHead)
                } else if exact_incarnation {
                    Err(CursorRefusal::Malformed)
                } else {
                    Err(CursorRefusal::WrongIncarnation)
                }
            }
            _ => Err(CursorRefusal::Malformed),
        }
    }

    pub open spec fn cursor_prefix(page: bool) -> Seq<u8> {
        if page { seq![b'a', b'g', b's', b'1', b'.'] } else { seq![b'a', b'g', b'1', b'.'] }
    }

    pub open spec fn cursor_wire_valid(bytes: Seq<u8>, page: bool) -> bool {
        let prefix = cursor_prefix(page);
        let dot = prefix.len() + 64;
        dot < bytes.len() <= 128 && bytes.take(prefix.len() as int) == prefix
            && incarnation_rule(bytes.subrange(prefix.len() as int, dot as int))
            && bytes[dot as int] == b'.'
    }

    pub open spec fn cursor_fields_rule(bytes: Seq<u8>, page: bool, result: Option<(&[u8], &[u8])>) -> bool {
        let start = cursor_prefix(page).len() as int;
        match result {
            Some((incarnation, suffix)) => cursor_wire_valid(bytes, page)
                && incarnation@ == bytes.subrange(start, start + 64)
                && suffix@ == bytes.skip(start + 65),
            None => !cursor_wire_valid(bytes, page),
        }
    }

    pub open spec fn coordinate_dot(bytes: Seq<u8>, index: int) -> bool {
        0 <= index < bytes.len() && bytes[index] == b'.'
            && forall|i: int| 0 <= i < index ==> #[trigger] bytes[i] != b'.'
    }

    pub open spec fn equal_cursor_bytes_rule(left: Seq<u8>, right: Seq<u8>) -> bool {
        left =~= right
    }

    pub open spec fn coordinate_separator_rule(bytes: Seq<u8>, result: Option<usize>) -> bool {
        match result {
            Some(index) => coordinate_dot(bytes, index as int),
            None => forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != b'.',
        }
    }

    pub open spec fn page_coordinates_rule(bytes: Seq<u8>, expected: Seq<u8>, head: u64) -> Result<(u64, u64), CursorRefusal> {
        let start = cursor_prefix(true).len() as int;
        let coordinates = bytes.skip(start + 65);
        if cursor_wire_valid(bytes, true) && exists|i: int| coordinate_dot(coordinates, i) {
            let dot = choose|i: int| coordinate_dot(coordinates, i);
            page_cursor_rule(
                crate::decimal_cursor::decoded_decimal_bytes(coordinates.skip(dot + 1)),
                crate::decimal_cursor::decoded_decimal_bytes(coordinates.take(dot)),
                head,
                bytes.subrange(start, start + 64) == expected,
            )
        } else {
            Err(CursorRefusal::Malformed)
        }
    }

    pub open spec fn event_coordinates_rule(bytes: Seq<u8>, expected: Seq<u8>, head: u64) -> Result<u64, CursorRefusal> {
        let start = cursor_prefix(false).len() as int;
        if cursor_wire_valid(bytes, false) {
            event_cursor_rule(crate::decimal_cursor::decoded_decimal_bytes(bytes.skip(start + 65)), head,
                bytes.subrange(start, start + 64) == expected)
        } else {
            Err(CursorRefusal::Malformed)
        }
    }

    pub open spec fn cursor_shape_rule(bytes: usize, prefix_matches: bool, incarnation: Seq<u8>) -> bool {
        bytes <= 128 && prefix_matches && incarnation_rule(incarnation)
    }

    pub open spec fn incarnation_rule(bytes: Seq<u8>) -> bool {
        bytes.len() == 64 && forall|i: int| 0 <= i < bytes.len()
            ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
    }

    pub open spec fn event_query_rule(bytes: usize) -> bool {
        bytes <= 1_024
    }

    pub open spec fn query_field_rule(allowed: Seq<&str>, seen: Seq<&str>, key: &str) -> bool {
        (exists|i: int| 0 <= i < allowed.len() && #[trigger] allowed[i]@ == key@)
            && (forall|i: int| 0 <= i < seen.len() ==> #[trigger] seen[i]@ != key@)
    }

    pub open spec fn agent_snapshot_default_rule(value: Option<&str>) -> Option<u16> {
        if value is None { Some(100) }
        else {
            let decoded = crate::decimal_cursor::decoded_decimal(value->Some_0);
            if decoded is Some && 1 <= decoded->Some_0 <= 200 {
                Some(decoded->Some_0 as u16)
            } else { None }
        }
    }

    pub open spec fn agent_follow_default_rule(value: Option<&str>) -> Option<bool> {
        if value is None || value->Some_0@ == "true"@ { Some(true) }
        else if value->Some_0@ == "false"@ { Some(false) }
        else { None }
    }

    pub open spec fn agent_ui_transport_rule(
        flag: bool, responses: bool, controls: bool, recorder: bool, result: AgentUiTransport,
    ) -> bool {
        result.live_fragments == recorder
            && (result.enabled <==> (flag && responses && controls && result.live_fragments))
    }

    pub open spec fn agent_wake_floor_rule(nanos: u128) -> Option<u64> {
        if nanos >= 100 * 1_000_000 { None } else { Some(100) }
    }

    pub open spec fn boolean_query_rule(value: &str) -> Option<bool> {
        if value@ == "true"@ { Some(true) }
        else if value@ == "false"@ { Some(false) }
        else { None }
    }

    pub open spec fn snapshot_limit_rule(decoded: Option<u64>, limit: Option<u16>) -> bool {
        let value = decoded.unwrap_or(0);
        let allowed = 1 <= value <= 200;
        match limit {
            Some(limit) => allowed && limit as u64 == value,
            None => !allowed,
        }
    }

    pub open spec fn tail_query_rule<'a>(
        follow: Option<bool>,
        query: Option<&'a str>,
        header: TailHeader<'a>,
    ) -> Result<(Option<&'a str>, bool), TailRefusal> {
        match (follow, header) {
            (None, _) | (_, TailHeader::Repeated) => Err(TailRefusal::Query),
            (Some(_), TailHeader::Invalid) => Err(TailRefusal::Cursor),
            (Some(follow), TailHeader::Missing) => Ok((query, follow)),
            (Some(follow), TailHeader::Cursor(text)) => match query {
                None => Ok((Some(text), follow)),
                Some(cursor) if cursor@ == text@ => Ok((query, follow)),
                Some(_) => Err(TailRefusal::Cursor),
            },
        }
    }

    pub open spec fn binding_principal_rule(caller_matches: bool, expected: Option<u64>, actual: u64) -> bool {
        caller_matches && match expected {
            None => true,
            Some(generation) => actual == generation,
        }
    }

    pub open spec fn binding_service_rule<S>(
        source: BindingSource,
        service: Option<S>,
    ) -> Result<Option<S>, BindingServiceUnavailable> {
        match (source, service) {
            (BindingSource::Binding, Some(s)) => Ok(Some(s)),
            (BindingSource::Binding, None) => Err(BindingServiceUnavailable),
            (_, _) => Ok(None),
        }
    }

    pub open spec fn binding_resolution_rule<I, R>(
        caller: BindingCaller<'_>,
        owner: StoredBindingOwner<'_>,
        expected_generation: Option<u64>,
        id: I,
        event: Option<R>,
        result: Result<BindingResolution<I, R>, BindingNotFound>,
    ) -> bool {
        let authorized = caller.subject@ == owner.subject@
            && caller.authorization@ == owner.authorization@
            && (expected_generation.is_none() || expected_generation == Some(owner.generation));
        match result {
            Ok(BindingResolution::Resolve(request)) => authorized && request == id && event.is_none(),
            Ok(BindingResolution::ResolveThenBind(request, original)) =>
                authorized && request == id && event == Some(original),
            Err(_) => !authorized,
        }
    }

    pub open spec fn event_context_key_rule<T>(caller: EventContextCaller<T>) -> Result<T, EventContextKeyRefusal> {
        match caller {
            EventContextCaller::Authenticated { caller, source: BindingSource::Binding } => Ok(caller),
            EventContextCaller::Authenticated { .. } =>
                Err(EventContextKeyRefusal::BindingRequired),
            EventContextCaller::Missing => Err(EventContextKeyRefusal::Unauthenticated),
        }
    }

    pub open spec fn event_context_version_rule(envelope: u16, activity: Option<u64>) -> bool {
        envelope == 1 && activity == Some(1)
    }

    pub open spec fn response_metadata_count_rule(count: usize) -> bool {
        count <= 16
    }

    pub open spec fn response_metadata_pair_rule(key_chars: usize, value_chars: usize) -> bool {
        key_chars <= 64 && value_chars <= 512
    }

    pub open spec fn response_options_rule(stream: bool, model: bool, store: bool) -> Result<(), ResponseOptionRefusal> {
        match (stream, model, store) {
            (false, _, _) => Err(ResponseOptionRefusal::Stream),
            (true, false, _) => Err(ResponseOptionRefusal::Model),
            (true, true, false) => Err(ResponseOptionRefusal::Store),
            (true, true, true) => Ok(()),
        }
    }

    pub open spec fn previous_response_rule(
        non_null: bool, has_body_conversation: bool, has_path_agent: bool,
    ) -> Result<(), PreviousResponseRefusal> {
        match (non_null, has_body_conversation || has_path_agent) {
            (false, _) => Ok(()),
            (true, false) => Err(PreviousResponseRefusal::Unsupported),
            (true, true) => Err(PreviousResponseRefusal::ConversationConflict),
        }
    }

    pub open spec fn response_conversation_rule<'a>(
        body: Option<Option<&'a str>>, path: Option<&'a str>,
    ) -> Result<&'a str, ResponseConversationRefusal> {
        match (body, path) {
            (None, None) => Err(ResponseConversationRefusal::Required),
            (None, Some(id)) => Ok(id),
            (Some(None), _) => Err(ResponseConversationRefusal::Invalid),
            (Some(Some(id)), Some(path_id)) if id@ != path_id@ => Err(ResponseConversationRefusal::AliasMismatch),
            (Some(Some(id)), _) => Ok(id),
        }
    }

    pub open spec fn response_predecessor_rule(
        decoded: Option<Option<u64>>, has_answer_context: bool,
    ) -> Result<Option<u64>, InvalidResponsePredecessor> {
        match decoded {
            None => Ok(None),
            Some(Some(turn)) if !has_answer_context && 1 <= turn <= 9_223_372_036_854_775_807u64 => Ok(Some(turn)),
            _ => Err(InvalidResponsePredecessor),
        }
    }

    pub open spec fn response_message_count_rule(count: usize) -> bool {
        0 < count < 2
    }

    pub open spec fn response_creation_field_rule(field: &str) -> bool {
        set!["conversation"@, "previous_response_id"@, "input"@, "stream"@, "metadata"@,
            "event_context"@, "answer_context"@, "after_turn_sequence"@, "task_acceptance"@,
            "model"@, "store"@].contains(field@)
    }

    pub open spec fn response_flag_rule(decoded: Option<Option<bool>>, required: bool) -> bool {
        decoded == Some(Some(true)) || (decoded.is_none() && !required)
    }

    pub open spec fn response_model_rule<T>(decoded: Option<Option<T>>) -> Result<Option<T>, InvalidResponseModel> {
        if decoded == Some(None) {
            Err(InvalidResponseModel)
        } else {
            Ok(decoded.unwrap_or(None))
        }
    }

    pub open spec fn user_message_rule(role: Option<&str>, kind: Option<Option<&str>>, extra: bool) -> bool {
        !extra && (match role { Some(role) => role@ == "user"@, None => false })
            && match kind {
                None => true,
                Some(Some(kind)) => kind@ == "message"@,
                Some(None) => false,
            }
    }

    pub open spec fn input_text_kind_rule(kind: Option<&str>, extra: bool) -> bool {
        !extra && (match kind { Some(kind) => kind@ == "input_text"@, None => false })
    }

    pub open spec fn responses_input_text_rule(text: &str) -> bool {
        text@.len() > 0
    }

    pub open spec fn model_name_rule(name: Option<&str>) -> &str {
        match name {
            Some(name) if name@.len() != 0 => name,
            _ => "deployment-default",
        }
    }

    pub open spec fn historical_model_rule<'a>(
        initial: Option<&'a str>, turn: u64, legacy_known: bool, row: ModelRow<'a>,
    ) -> ModelStep<'a> {
        match row {
            ModelRow::SettingsChanged => ModelStep::Continue { legacy_known: false },
            ModelRow::Turn { sequence, turn_sequence, model } if sequence == turn && turn_sequence == turn => {
                let name = match (model, legacy_known) {
                    (None, false) => "unknown",
                    (None, true) => model_name_rule(initial),
                    (Some(name), _) => model_name_rule(Some(name)),
                };
                ModelStep::Found(name)
            }
            _ => ModelStep::Continue { legacy_known },
        }
    }

    pub open spec fn model_turn_matches(row: ModelRow<'_>, turn: u64) -> bool {
        match row {
            ModelRow::Turn { sequence, turn_sequence, .. } => sequence == turn && turn_sequence == turn,
            _ => false,
        }
    }

    pub open spec fn legacy_model_known(rows: Seq<ModelRow<'_>>, before: int) -> bool {
        forall|i: int| 0 <= i < before ==> !(#[trigger] rows[i] is SettingsChanged)
    }

    pub open spec fn first_model_turn(rows: Seq<ModelRow<'_>>, turn: u64, index: int) -> bool {
        0 <= index < rows.len() && model_turn_matches(rows[index], turn)
            && forall|i: int| 0 <= i < index ==> !#[trigger] model_turn_matches(rows[i], turn)
    }

    pub open spec fn historical_models_rule<'a>(
        initial: Option<&'a str>, turn: u64, rows: Seq<ModelRow<'a>>, result: Option<&'a str>,
    ) -> bool {
        match result {
            Some(name) => exists|i: int| #[trigger] first_model_turn(rows, turn, i)
                && historical_model_rule(initial, turn, legacy_model_known(rows, i), rows[i]) == ModelStep::Found(name),
            None => forall|i: int| 0 <= i < rows.len() ==> !#[trigger] model_turn_matches(rows[i], turn),
        }
    }

    pub open spec fn live_release_rule(
        event_wake: bool,
        released: (Option<u64>, Option<u64>),
        current: (Option<u64>, Option<u64>),
    ) -> FragmentRelease {
        if current == released {
            FragmentRelease::Deliver
        } else {
            FragmentRelease::Defer { catch_up: event_wake }
        }
    }

    pub open spec fn agent_tail_read_rule(
        event_wake: bool, follow: bool, after: u64, head: u64, catchup: bool, result: AgentTailRead,
    ) -> bool {
        let caught_up = after == head && !catchup;
        let subscription = event_wake && follow;
        match result {
            AgentTailRead::Read => !caught_up,
            AgentTailRead::Observe => caught_up && subscription,
            AgentTailRead::Poll => caught_up && !subscription,
        }
    }

    pub open spec fn deferred_fragment_rule(facts: DeferredFragmentFacts) -> DeferredFragment {
        match (facts.current_owner, facts.same_agent && facts.same_turn, facts.same_generation) {
            (false, _, _) => DeferredFragment::Gap,
            (true, false, _) => DeferredFragment::Drop,
            (true, true, false) => DeferredFragment::CountLoss,
            (true, true, true) => {
                if facts.after <= facts.head && (facts.thought || facts.after >= facts.committed) {
                    DeferredFragment::Keep
                } else {
                    DeferredFragment::Drop
                }
            }
        }
    }

    pub open spec fn replay_read_deadline_rule(position: Ordering) -> bool {
        position == Ordering::Less
    }

    pub open spec fn replay_timeout_rule(grant_position: Option<Ordering>, result: ReplayTimeout) -> bool {
        match result {
            ReplayTimeout::ExpiredGrant => grant_position.is_some() && grant_position != Some(Ordering::Less),
            ReplayTimeout::ReadDeadline => grant_position.is_none() || grant_position == Some(Ordering::Less),
        }
    }

    pub open spec fn replay_retry_rule(
        budget: ReplayRetryBudget, before_deadline: bool, recoverable: bool,
        next: Option<ReplayRetryBudget>,
    ) -> bool {
        let eligible = budget is Available && before_deadline && recoverable;
        match next {
            Some(ReplayRetryBudget::Spent) => eligible,
            Some(ReplayRetryBudget::Available) => false,
            None => !eligible,
        }
    }

    pub open spec fn replay_frame_rule(expected: u64, sequence: u64) -> ReplayFrame {
        if sequence == expected && (sequence as int + 1) <= u64::MAX as int {
            ReplayFrame::Send((sequence as int + 1) as u64)
        } else if sequence < expected {
            ReplayFrame::Duplicate
        } else {
            ReplayFrame::Gap
        }
    }

    pub open spec fn response_page_cursor_rule(after: Option<u64>, last: Option<u64>) -> bool {
        after.is_none() || match (after, last) {
            (Some(after), Some(last)) => after <= last,
            _ => false,
        }
    }

    pub open spec fn release_check_rule(event_wake: bool, expired: bool, fragment: bool) -> ReleaseCheck {
        match (event_wake && expired, fragment) {
            (true, _) => ReleaseCheck::Expired,
            (false, true) => ReleaseCheck::Fragment,
            (false, false) => ReleaseCheck::Durable,
        }
    }

    pub open spec fn fragment_check_rule(recheck: bool, observing: bool, event_wake: bool) -> FragmentCheck {
        if recheck || observing {
            if event_wake { FragmentCheck::CurrentHeader } else { FragmentCheck::StoredHeader }
        } else {
            FragmentCheck::Standing
        }
    }

    pub open spec fn indexed_event_count_rule(
        counts: &IndexedReplayCounts, includes_tools: bool, result: Option<u64>,
    ) -> bool {
        // Completed message frames, nonempty parts and deltas contribute to the
        // prefix. An open message has two opening frames.
        let open_frames = if counts.open_text_bytes == 0 { 0int } else { 2int };
        let prefix = 5 * counts.messages as int + counts.nonempty_messages as int
            + counts.text_deltas as int + open_frames;
        let tool_frames = if includes_tools {
            2 * (counts.tool_starts as int + counts.tool_finishes as int)
        } else {
            0int
        };
        let wire_count = prefix - counts.finished_deltas as int + tool_frames;
        let is_representable = counts.finished_deltas as int <= prefix <= u64::MAX as int
            && wire_count <= 9_007_199_254_740_991int;
        match result {
            Some(count) => is_representable && count as int == wire_count,
            None => !is_representable,
        }
    }

    pub open spec fn indexed_text_delta_rule(
        offset: u32, content_bytes: usize, before: (u64, u32), after: (u64, u32),
    ) -> bool {
        after.0 > before.0 && offset == before.1 && after.1 as int == offset as int + content_bytes as int
    }

    pub open spec fn tool_position_rule(expected: (u64, u64), observed: (u64, u64)) -> bool {
        expected == observed
    }

    pub open spec fn indexed_text_source_rule(ordinal: u64, finalized: u64, open: bool) -> Option<IndexedTextSource> {
        if ordinal < finalized {
            Some(IndexedTextSource::Finalized(ordinal))
        } else if ordinal == finalized && open {
            Some(IndexedTextSource::Open)
        } else {
            None
        }
    }

    pub open spec fn indexed_final_text_rule(
        content_bytes: usize, open_bytes: u32, before: (u64, u64), after: (u64, u64),
        result: Option<FinalText>,
    ) -> bool {
        let nonempty_count = before.1 as int + if content_bytes > 0 { 1int } else { 0int };
        let counters_match = after.0 > before.0 && after.1 as int == nonempty_count;
        let closes_open = open_bytes > 0 && content_bytes as int == open_bytes as int;
        match result {
            Some(FinalText::Standalone) => counters_match && open_bytes == 0,
            Some(FinalText::CloseOpen) => counters_match && closes_open,
            None => !(counters_match && (open_bytes == 0 || closes_open)),
        }
    }

    pub open spec fn approval_projection_rule(requested: bool, review: bool, event: ApprovalEvent) -> ApprovalProjection {
        match (requested, event, review) {
            (_, ApprovalEvent::Other, _) | (true, ApprovalEvent::Resolved, _) => ApprovalProjection::Keep,
            (false, _, _) => ApprovalProjection::Refuse,
            (true, ApprovalEvent::Requested, true) => ApprovalProjection::ShowInbox,
            (true, ApprovalEvent::Requested, false) => ApprovalProjection::ClearInbox,
        }
    }

    pub open spec fn initial_paged_replay_rule(after: Option<u64>, next: Option<u64>) -> bool {
        match (after, next) {
            (None, _) => next == Some(0),
            (Some(last), Some(next)) => next as int == last + 1,
            (Some(last), None) => last == u64::MAX,
        }
    }

    pub open spec fn launch_step_rule(previous: u64, requested: &str, observed: &str, seq: u64) -> Option<u64> {
        if requested@ == observed@ && previous < seq {
            Some(seq)
        } else {
            None
        }
    }

    pub open spec fn launch_page_rule(requested: &str, rows: Seq<(&str, u64)>, after: u64, limit: u16) -> bool {
        rows.len() <= limit && forall|i: int| 0 <= i < rows.len() ==> {
            let row = #[trigger] rows[i];
            let predecessor = if i == 0 { after } else { rows[i - 1].1 };
            row.0@ == requested@ && row.1 > predecessor
        }
    }

    pub open spec fn launch_cursor_source_rule(header: Option<u64>, query: Option<u64>) -> u64 {
        header.unwrap_or(query.unwrap_or(0))
    }

    pub open spec fn launch_page_limit_rule(decoded: Option<u64>, maximum: u16) -> Option<u16> {
        match decoded {
            Some(n) if 1 <= n <= maximum => Some(n as u16),
            _ => None,
        }
    }

    pub open spec fn launch_id_rule(bytes: Seq<u8>) -> bool {
        5 <= bytes.len() <= 128 && bytes.take(4) == seq![b'l', b'c', b'h', b'_']
            && forall|i: int| 4 <= i < bytes.len() ==> launch_id_byte(#[trigger] bytes[i])
    }

    pub open spec fn launch_id_byte(byte: u8) -> bool {
        b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || byte == b'_' || byte == b'-'
    }

    pub open spec fn responses_replay_rule(
        query: Result<Option<u64>, ()>,
        header: ReplayHeader,
    ) -> Result<Option<u64>, ReplayRefusal> {
        match (query, header) {
            (Err(()), _) => Err(ReplayRefusal::Query),
            (Ok(_), ReplayHeader::Multiple) => Err(ReplayRefusal::MultipleHeaders),
            (Ok(_), ReplayHeader::Invalid) => Err(ReplayRefusal::InvalidHeader),
            (Ok(Some(query_cursor)), ReplayHeader::Sequence(header_cursor)) =>
                if query_cursor == header_cursor {
                    Ok(Some(query_cursor))
                } else {
                    Err(ReplayRefusal::Disagreement)
                },
            (Ok(None), ReplayHeader::Sequence(cursor)) => Ok(Some(cursor)),
            (Ok(cursor), ReplayHeader::Missing) => Ok(cursor),
        }
    }

    pub open spec fn nonblank_response_text(text: &str) -> bool {
        exists|i: int| 0 <= i < text@.len() && !(#[trigger] text@[i]).is_whitespace()
    }

    pub open spec fn accepted_nonblank(text: Option<&str>) -> Option<&str> {
        match text {
            Some(text) if nonblank_response_text(text) => Some(text),
            _ => None,
        }
    }

    pub open spec fn response_nonblank_rule(text: Option<&str>, result: Option<&str>) -> bool {
        result == accepted_nonblank(text)
    }

    pub open spec fn conversation_text<'a>(decoded: DecodedConversation<'a>) -> Option<&'a str> {
        match decoded {
            DecodedConversation::Text(text) => Some(text),
            DecodedConversation::Object { fields: 1, id } => id,
            _ => None,
        }
    }

    pub open spec fn conversation_shape_rule(
        decoded: DecodedConversation<'_>, result: Option<&str>,
    ) -> bool {
        response_nonblank_rule(conversation_text(decoded), result)
    }

    pub open spec fn first_response_field_rule(fields: Seq<&str>, result: Option<usize>) -> bool {
        let prefix = match result {
            Some(at) => at as int,
            None => fields.len() as int,
        };
        (forall|i: int| 0 <= i < prefix ==> response_creation_field_rule(#[trigger] fields[i]))
            && (result.is_none() || prefix < fields.len() && !response_creation_field_rule(fields[prefix]))
    }

    pub open spec fn response_metadata_rule(pairs: Seq<(usize, usize)>, result: bool) -> bool {
        result <==> pairs.len() <= 16
            && forall|i: int| 0 <= i < pairs.len()
                ==> response_metadata_pair_rule((#[trigger] pairs[i]).0, pairs[i].1)
    }

    pub open spec fn create_conversation<'a>(options: DecodedResponseOptions<'a>)
        -> Result<&'a str, ResponseConversationRefusal>
    {
        let body = match options.conversation {
            Some(value) => Some(accepted_nonblank(conversation_text(value))),
            None => None,
        };
        response_conversation_rule(body, options.path_agent)
    }

    pub open spec fn response_create_plan_rule(
        options: DecodedResponseOptions, result: Result<ResponseCreateOptions, ResponseCreateRefusal>,
    ) -> bool {
        let previous = previous_response_rule(
            options.has_previous_response, options.conversation.is_some(), options.path_agent.is_some());
        let fields = options.fields@;
        let all_fields = forall|i: int| 0 <= i < fields.len()
            ==> response_creation_field_rule(#[trigger] fields[i]);
        let stream = options.stream == Some(Some(true));
        let conversation = create_conversation(options);
        let model = match options.model {
            Some(text) => Some(accepted_nonblank(text)),
            None => None,
        };
        let store = options.store.is_none() || options.store == Some(Some(true));
        match result {
            Err(ResponseCreateRefusal::Previous(reason)) => previous == Err(reason),
            Err(ResponseCreateRefusal::Field(field)) => previous.is_ok()
                && exists|i: usize| first_response_field_rule(fields, Some(i)) && fields[i as int] == field,
            Err(ResponseCreateRefusal::Stream) => previous.is_ok() && all_fields && !stream,
            Err(ResponseCreateRefusal::Conversation(reason)) => previous.is_ok() && all_fields
                && stream && conversation == Err(reason),
            Err(ResponseCreateRefusal::Model) => previous.is_ok() && all_fields && stream
                && conversation.is_ok() && model == Some(None),
            Err(ResponseCreateRefusal::Store) => previous.is_ok() && all_fields && stream
                && conversation.is_ok() && model != Some(None) && !store,
            Ok(plan) => previous.is_ok() && all_fields && stream && conversation == Ok(plan.agent)
                && model != Some(None) && model.unwrap_or(None) == plan.model && store,
        }
    }

    pub open spec fn input_part_text(part: DecodedInputPart<'_>) -> Option<&str> {
        if part.fields == 2 && part.kind.is_some() && part.kind.unwrap()@ == "input_text"@ {
            part.text
        } else {
            None
        }
    }

    pub open spec fn selected_message_text(decoded: DecodedResponseInput) -> DecodedMessageText {
        match decoded {
            DecodedResponseInput::Text(text) => DecodedMessageText::Text(text),
            DecodedResponseInput::Messages { count: 1, first: Some(first) }
                if user_message_rule(first.role, first.kind, first.fields != if first.kind.is_some() { 3usize } else { 2usize })
                => first.content,
            _ => DecodedMessageText::Invalid,
        }
    }

    pub open spec fn response_input_parts<'a>(decoded: DecodedResponseInput<'a>) -> Option<&'a [DecodedInputPart<'a>]> {
        match selected_message_text(decoded) {
            DecodedMessageText::Parts(parts) => Some(parts),
            _ => None,
        }
    }

    pub open spec fn response_text_parts_rule(
        decoded: DecodedResponseInput, result: Option<Vec<&str>>,
    ) -> bool {
        match selected_message_text(decoded) {
            DecodedMessageText::Invalid => result.is_none(),
            DecodedMessageText::Text(text) => result.is_some() && result.unwrap()@ =~= seq![text],
            DecodedMessageText::Parts(parts) => match result {
                Some(texts) => texts@.len() == parts@.len()
                    && forall|i: int| 0 <= i < parts@.len()
                        ==> input_part_text(#[trigger] parts@[i]) == Some(texts@[i]),
                None => exists|i: int| 0 <= i < parts@.len()
                    && #[trigger] input_part_text(parts@[i]).is_none(),
            },
        }
    }

    pub open spec fn items_field_rule(field: &str) -> bool {
        field@ == "after"@ || field@ == "before"@ || field@ == "limit"@ || field@ == "order"@
    }

    pub open spec fn items_query_rule(
        limit: Option<Option<usize>>, order: Option<&str>, after: Option<&str>, before: Option<&str>,
        result: Result<ItemsQuery, ItemsQueryError>,
    ) -> bool {
        let size = if limit is None { Some(20usize) } else { limit->Some_0 };
        let valid_size = size is Some && 1 <= size->Some_0 <= 100;
        let ascending = order is Some && order->Some_0@ == "asc"@;
        let valid_order = order is None || ascending || order->Some_0@ == "desc"@;
        let exclusive = after is None || before is None;
        match result {
            Err(ItemsQueryError::Limit) => !valid_size,
            Err(ItemsQueryError::Order) => valid_size && !valid_order,
            Err(ItemsQueryError::BothCursors) => valid_size && valid_order && !exclusive,
            Ok(query) => valid_size && valid_order && exclusive
                && query.limit == size->Some_0 && query.ascending == ascending
                && match query.cursor {
                    ItemsCursor::Initial => after is None && before is None,
                    ItemsCursor::After(id) => after == Some(id),
                    ItemsCursor::Before(id) => before == Some(id),
                },
        }
    }

    pub open spec fn item_position_rule(ids: Seq<&str>, id: &str, index: Option<usize>) -> bool {
        match index {
            None => forall|i: int| 0 <= i < ids.len() ==> #[trigger] ids[i]@ != id@,
            Some(at) => at < ids.len() && ids[at as int]@ == id@
                && forall|i: int| 0 <= i < at ==> #[trigger] ids[i]@ != id@,
        }
    }

    pub open spec fn page_extent(page: ItemsPage, limit: usize, available: int) -> bool {
        page.count <= available && page.count <= limit
            && (page.count == available || page.count == limit)
            && (page.has_more <==> page.count < available)
    }

    pub open spec fn items_page_rule(
        ids: Seq<&str>, query: ItemsQuery, result: Result<ItemsPage, MissingItemCursor>,
    ) -> bool {
        match (query.cursor, result) {
            (ItemsCursor::Initial, Ok(page)) => page.start == 0 && page_extent(page, query.limit, ids.len() as int),
            (ItemsCursor::After(id), Ok(page)) => page.start > 0
                && item_position_rule(ids, id, Some((page.start - 1) as usize))
                && page_extent(page, query.limit, ids.len() - page.start),
            (ItemsCursor::Before(id), Ok(page)) => page.start + page.count < ids.len()
                && item_position_rule(ids, id, Some((page.start + page.count) as usize))
                && page_extent(page, query.limit, page.start + page.count),
            (ItemsCursor::After(id), Err(MissingItemCursor::After)) => item_position_rule(ids, id, None),
            (ItemsCursor::Before(id), Err(MissingItemCursor::Before)) => item_position_rule(ids, id, None),
            _ => false,
        }
    }

    pub open spec fn live_disposition_rule(
        header: LiveHeader, source: LiveSource, wake: bool, result: LiveDisposition,
    ) -> bool {
        let own = source.agent@ == header.agent@;
        let recorded = source.after <= header.head;
        let turn = header.turn == Some(source.turn);
        let same_runtime = header.generation == Some(source.generation);
        let uncommitted = source.kind == LiveKind::Thought || header.committed <= source.after;
        let current = own && recorded && turn;
        match result {
            LiveDisposition::Hold => own && !recorded,
            LiveDisposition::Queue => current && same_runtime && uncommitted,
            LiveDisposition::Gap => current && !same_runtime && wake,
            LiveDisposition::Ignore => !own || (recorded && (!turn || (!same_runtime && !wake)
                || (same_runtime && !uncommitted))),
        }
    }

    pub open spec fn current_live_rule(header: LiveHeader, source: LiveSource) -> bool {
        header.agent@ == source.agent@ && header.generation == Some(source.generation)
            && header.turn == Some(source.turn)
            && (source.kind == LiveKind::Thought || source.after >= header.committed)
    }

    pub open spec fn deferred_live_rule(
        header: LiveHeader, source: LiveSource, owner_current: bool,
    ) -> DeferredFragment {
        if !owner_current {
            DeferredFragment::Gap
        } else if source.agent@ != header.agent@ || Some(source.turn) != header.turn {
            DeferredFragment::Drop
        } else if Some(source.generation) != header.generation {
            DeferredFragment::CountLoss
        } else if source.after <= header.head && current_live_rule(header, source) {
            DeferredFragment::Keep
        } else {
            DeferredFragment::Drop
        }
    }

    pub open spec fn stream_owner_rule(previous: StreamOwner, current: StreamOwner) -> bool {
        (previous.agent@, previous.instance@, previous.epoch, previous.protocol)
            == (current.agent@, current.instance@, current.epoch, current.protocol)
    }

    pub open spec fn stream_head_rule(previous: StreamHead, current: StreamHead) -> bool {
        (previous.agent@, previous.created@, previous.generation, previous.turn, previous.head)
            == (current.agent@, current.created@, current.generation, current.turn, current.head)
    }

    pub open spec fn reattach_rule(facts: ReattachFacts, time: std::cmp::Ordering, result: ReattachStep) -> bool {
        let drained = facts.drained is Some
            && stream_owner_rule(facts.drained->Some_0.0, facts.interrupted)
            && stream_head_rule(facts.drained->Some_0.1, facts.current);
        let idle = facts.current.generation is Some && facts.current.turn is None;
        let clear = !facts.held && facts.deferred == 0 && facts.discarded == 0;
        let ready = drained && idle && clear && facts.after == facts.current.head;
        match result {
            ReattachStep::Expired => time != std::cmp::Ordering::Less,
            ReattachStep::Ineligible => time == std::cmp::Ordering::Less && !ready,
            ReattachStep::Subscribe => time == std::cmp::Ordering::Less && ready,
        }
    }

    pub open spec fn live_interruption_rule(had_input: bool) -> LiveInterruption {
        if had_input { LiveInterruption::CatchUp } else { LiveInterruption::Reattach }
    }

    pub open spec fn drained_owner_rule(
        original: StreamOwner, previous: Option<StreamOwner>, bound: Option<StreamOwner>,
    ) -> bool {
        (previous is None || !stream_owner_rule(previous->Some_0, original))
            && bound is Some && stream_owner_rule(bound->Some_0, original)
    }

    pub open spec fn live_tail_rule(follow: bool, after: u64, head: u64) -> bool {
        follow && after == head
    }

    pub open spec fn wait_for_live_rule(
        gap: bool, losses: u64, deferred: usize, held: Option<u64>, head: u64,
    ) -> bool {
        !(gap || losses > 0 || deferred > 0 || (held is Some && held->Some_0 <= head))
    }

    pub open spec fn refresh_tail_rule(previous: StreamHead, observed: StreamHead, after: u64) -> bool {
        !(stream_head_rule(previous, observed) && observed.head <= after)
    }

    pub open spec fn stream_opening_rule(
        follow: bool, event_wake: bool, observing: bool, result: StreamOpening,
    ) -> bool {
        &&& result.live == follow && result.gap == follow
        &&& (result.wake <==> event_wake || observing)
        &&& (result.heads <==> follow && (event_wake || observing))
        &&& result.bounded == !follow
    }

    pub open spec fn stream_bound_rule(bounded: bool, head: u64) -> Option<u64> {
        if bounded { Some(head) } else { None }
    }

    pub open spec fn stream_end_rule(follow: bool, after: u64, through: u64) -> bool {
        !(follow || after < through)
    }

    pub open spec fn stream_payload_rule(bytes: usize, maximum: usize) -> bool {
        !(maximum < bytes)
    }

    pub open spec fn live_batch_rule(required: bool, count: usize) -> bool {
        !(!required && count == 0)
    }

    pub open spec fn release_authorized_rule<E>(read: Option<Result<(), E>>) -> bool {
        read is Some && read->Some_0 is Ok
    }

    pub open spec fn discovery_step_rule(
        sequence: u64, row: Option<u64>, kind: &str, result: DiscoveryStep,
    ) -> bool {
        match result {
            DiscoveryStep::Stop => row != Some(sequence),
            DiscoveryStep::Attach => row == Some(sequence) && kind@ == "RUN_ERROR"@,
            DiscoveryStep::Skip => row == Some(sequence) && kind@ != "RUN_ERROR"@,
        }
    }

    pub open spec fn current_run_rule(ended: bool, run: Option<u64>, current: Option<u64>) -> bool {
        !ended && run is Some && current == Some(run->Some_0)
    }

    pub open spec fn replay_queue_step_rule(
        observing: bool, pending: usize, text: bool, sources: usize, result: ReplayQueueStep,
    ) -> bool {
        let ready = observing && pending == 0;
        match result {
            ReplayQueueStep::Wait => !ready,
            ReplayQueueStep::ContinueText => ready && text,
            ReplayQueueStep::Read => ready && !text && sources != 0,
            ReplayQueueStep::Empty => ready && !text && sources == 0,
        }
    }

    pub open spec fn agui_fragment_rule(header: LiveHeader, source: LiveSource, result: AguiFragment) -> bool {
        let selected = current_live_rule(header, source);
        match result {
            AguiFragment::Ignore => !selected,
            AguiFragment::Hold => selected && header.head < source.after,
            AguiFragment::Publish => selected && source.after <= header.head,
        }
    }

    pub open spec fn agui_row_rule(
        after: u64, sequence: u64, run: Option<u64>, turn: u64, started: Option<u64>, result: AguiRow,
    ) -> bool {
        let different = started is Some && run is Some && started != run;
        match result {
            AguiRow::Skip => sequence <= after,
            AguiRow::End => after < sequence && different,
            AguiRow::Project(current) => after < sequence && !different && current == started.unwrap_or(turn),
        }
    }

    pub open spec fn text_boundary(bytes: Seq<u8>, index: int) -> bool {
        index == bytes.len() || (0 <= index < bytes.len() && !(128 <= bytes[index] < 192))
    }

    pub open spec fn text_step_rule(stage: u8, bytes: Seq<u8>, offset: usize, result: TextStep) -> bool {
        match result {
            TextStep::Start => stage == 0,
            TextStep::Finish => stage > 1 || (stage == 1 && offset > bytes.len()),
            TextStep::Delta { end, complete } => {
                &&& stage == 1
                &&& offset <= end <= bytes.len()
                &&& end <= offset + 8192
                &&& end == offset || text_boundary(bytes, end as int)
                &&& complete == (end == bytes.len())
                &&& forall|i: int| end < i <= bytes.len() && i <= offset + 8192 ==> !text_boundary(bytes, i)
                &&& end < bytes.len() && end < offset + 8192 ==>
                    offset + 8192 < bytes.len() && 128 <= bytes[offset + 8192] < 192
            },
        }
    }

    pub open spec fn agui_opening_rule(resource: bool, turn: Option<u64>, result: AguiOpening) -> bool {
        match result {
            AguiOpening::Owner => !resource && turn is None,
            AguiOpening::Resource => resource && turn is None,
            AguiOpening::OwnerRun(sequence) => !resource && turn == Some(sequence),
            AguiOpening::ResourceRun(sequence) => resource && turn == Some(sequence),
        }
    }

    pub open spec fn agui_header_rule(
        position: Option<(u64, Option<u64>)>, first: Option<&[u8]>, second: Option<&[u8]>,
        result: Option<(u64, Option<u64>)>,
    ) -> bool {
        let decoded = match first {
            Some(bytes) => crate::decimal_cursor::decoded_decimal_bytes(bytes@),
            None => None,
        };
        if second is Some || position is None || (first is Some && decoded is None) {
            result is None
        } else {
            let (after, turn) = position->Some_0;
            match result {
                None => agui_resume(after, turn, decoded, None),
                Some((cursor, selected)) => selected == turn && agui_resume(after, turn, decoded, Some(cursor)),
            }
        }
    }

    pub open spec fn agui_refusal_rule(
        error: AguiFailure, resume: bool, after: u64, head: Option<u64>, result: AguiRefusal,
    ) -> bool {
        match result {
            AguiRefusal::TurnNotFound => error is UnknownRun && resume,
            AguiRefusal::Unavailable => error is UnknownRun && !resume,
            AguiRefusal::BeyondHead(bound) => error is InvalidPage && head == Some(bound) && bound < after,
            AguiRefusal::Read => error is Other || (error is InvalidPage && (head is None || after <= head->Some_0)),
        }
    }

    pub open spec fn agui_source_rule(after: u64, sequence: u64) -> bool {
        after < sequence
    }

    pub open spec fn agui_close_rule(run: Option<u64>, terminal: bool) -> bool {
        !(run is None || !terminal)
    }

    pub open spec fn agui_budget_rule(frames: usize, bytes: usize) -> bool {
        !(frames > 200 || bytes > 4194304)
    }

    pub open spec fn agui_drain_rule(sources: usize, text: bool, through: Option<u64>, after: u64) -> bool {
        through is Some && through->Some_0 <= after && sources == 0 && !text
    }

    pub open spec fn agui_interrupt_rule(after: u64, sequence: Option<u64>) -> bool {
        sequence is Some && sequence->Some_0 == after
    }

    pub open spec fn agui_live_rule(ended: bool, follow: bool) -> bool {
        !(ended || !follow)
    }

    pub open spec fn agui_text_role_rule(kind: AguiTextRole, result: Option<&str>) -> bool {
        match result {
            None => kind is Other,
            Some(role) => (kind is User && role@ == "user"@) || (kind is Assistant && role@ == "assistant"@),
        }
    }

    pub open spec fn agui_path_rule(enabled: bool, run: Option<u64>, result: AguiPath) -> bool {
        match result {
            AguiPath::Legacy => !enabled,
            AguiPath::Bounded => enabled && run is None,
            AguiPath::Submitted(sequence) => enabled && run == Some(sequence),
        }
    }

    pub open spec fn agui_grant_rule<T>(resource: bool, matched: Option<&T>, result: AguiGrant) -> bool {
        match result {
            AguiGrant::Reuse => matched is Some,
            AguiGrant::Request => matched is None && resource,
            AguiGrant::Owner => matched is None && !resource,
        }
    }

    pub open spec fn agui_follow_rule(requested: Option<bool>) -> bool {
        requested != Some(false)
    }

    pub open spec fn agui_turn_rule(run: Option<u64>, turn: u64, started: Option<u64>, result: Option<u64>) -> bool {
        match result {
            None => run is Some && started is Some && started != run,
            Some(current) => (started is None || run is None || run == started) && current == started.unwrap_or(turn),
        }
    }

    pub open spec fn agui_refresh_rule(
        previous: Option<StreamHead>, current: StreamHead, after: u64, result: AguiRefresh,
    ) -> bool {
        let lost = previous is Some && (previous->Some_0.created@ != current.created@ || current.head < previous->Some_0.head);
        let same = previous is Some && stream_head_rule(previous->Some_0, current);
        match result {
            AguiRefresh::Lost => lost,
            AguiRefresh::CatchUp => !lost && (!same || after < current.head),
            AguiRefresh::Current => same && current.head <= after,
        }
    }

    pub open spec fn agui_page_scope_rule(follow: bool, observing: bool) -> bool {
        !(follow || observing)
    }

    pub open spec fn agui_incarnation_rule(previous: Option<&str>, actual: &str) -> bool {
        previous is Some && previous->Some_0@ == actual@
    }

    pub open spec fn agui_initial_read_rule(
        after: u64, run: Option<u64>, head: u64, follow: bool, result: AguiInitialRead,
    ) -> bool {
        let valid = run is None || 0 < run->Some_0 <= head;
        match result {
            AguiInitialRead::BeyondHead => after > head,
            AguiInitialRead::MissingRun => after <= head && !valid,
            AguiInitialRead::Seek { prefix, through } => {
                &&& after <= head && valid
                &&& after <= prefix <= head
                &&& run is None || run->Some_0 as int - 1 <= prefix
                &&& prefix == after || (run is Some && prefix == run->Some_0 as int - 1)
                &&& if follow { through is None } else { through == Some(head) }
            },
        }
    }

    pub open spec fn agui_turn_start_rule(run: Option<u64>, sequence: u64, started: Option<u64>) -> bool {
        run is Some && started == run && run->Some_0 == sequence
    }

    pub open spec fn agui_resume_turn_rule(
        turn: u64, after: u64, found: bool, resume: bool, terminal: Option<u64>,
        head: Option<u64>, active: Option<u64>, approvals: usize, result: AguiResume,
    ) -> bool {
        let known = after < turn || found;
        let at_end = terminal == Some(after);
        let past_end = terminal is Some && after > terminal->Some_0;
        let can_continue = !past_end && !at_end;
        let waiting = head == Some(after) && active == Some(turn) && approvals != 0;
        match result {
            AguiResume::Unknown => !known,
            AguiResume::InvalidPage => known && resume && past_end,
            AguiResume::Terminal => known && resume && at_end,
            AguiResume::Pending => known && resume && can_continue && waiting,
            AguiResume::Submitted => known && !resume && turn <= after,
            AguiResume::Continue => known && if resume { can_continue && !waiting } else { after < turn },
        }
    }

    pub open spec fn agui_validation_rule(
        observation: Option<bool>, grant: Option<bool>, expiry: Option<u128>, follow: bool, result: AguiValidation,
    ) -> bool {
        let ended = observation == Some(false);
        let expired = grant is Some && expiry == Some(0u128);
        let fresh = grant is Some && (!follow || observation is Some || grant == Some(false));
        match result {
            AguiValidation::CustodyEnded => ended,
            AguiValidation::Expired => !ended && expired,
            AguiValidation::Fresh => !ended && !expired && fresh,
            AguiValidation::Cached => !ended && !expired && !fresh,
        }
    }

    pub open spec fn agui_cache_rule(force: bool, age: u128, observed: bool) -> bool {
        !force && age < 1_000_000_000 && observed
    }

    pub open spec fn agui_terminal_rule(
        run: Option<u64>, turn: u64, found: bool, prior: Option<u64>, record: AguiEnd,
    ) -> bool {
        let closes = match record {
            AguiEnd::Completed(seq) => seq == turn,
            AguiEnd::Failed(seq) => seq == turn,
            AguiEnd::Interrupted(seq) => seq == turn,
            AguiEnd::Stopped => true,
            AguiEnd::Deleted => true,
            AguiEnd::Other => false,
        };
        closes && found && prior is None && run == Some(turn)
    }

    pub open spec fn agui_missing_rule(run: Option<u64>, after: u64, cursor: u64, found: bool) -> bool {
        run is Some && after < run->Some_0 <= cursor && !found
    }

    pub open spec fn agui_submit_rule(run: Option<u64>, after: u64) -> bool {
        run is Some && run->Some_0 <= after
    }

    pub open spec fn agui_release_rule(
        live: bool, original: Option<StreamHead>, current: Option<StreamHead>,
        kind: &str, owner: bool, result: AguiRelease,
    ) -> bool {
        let same = (original is None && current is None) ||
            (original is Some && current is Some && stream_head_rule(original->Some_0, current->Some_0));
        let stale = live && !same;
        let hidden = !owner && kind@ == "REASONING_MESSAGE_CONTENT"@;
        match result {
            AguiRelease::LoseBatch => stale,
            AguiRelease::Suppress => !stale && hidden,
            AguiRelease::Deliver => !stale && !hidden,
        }
    }

    pub open spec fn agui_waiting_rule(ended: bool, run: Option<u64>, active: Option<u64>, waiting: bool) -> bool {
        !ended && waiting && active is Some && active == run
    }

    pub open spec fn launch_standing_rule(status: Option<bool>, result: LaunchStanding) -> bool {
        match result {
            LaunchStanding::Admit => status == Some(false),
            LaunchStanding::Erasing => status == Some(true),
            LaunchStanding::Unavailable => status is None,
        }
    }

    pub open spec fn launch_poll_rule(
        buffered: usize, follow: bool, previous: usize, limit: u16, result: LaunchPoll,
    ) -> bool {
        let next = buffered == 0 && follow;
        match result {
            LaunchPoll::Deliver => buffered > 0,
            LaunchPoll::Stop => buffered == 0 && !follow,
            LaunchPoll::Read => next && previous == limit,
            LaunchPoll::Wait => next && previous != limit,
        }
    }

    pub open spec fn launch_head_rule(after: u64, head: u64) -> bool {
        !(head < after)
    }

    pub open spec fn launch_options_rule(limit: Option<u16>, follow: Option<bool>, default_limit: u16) -> (u16, bool) {
        (if limit is Some { limit->Some_0 } else { default_limit }, follow != Some(false))
    }

    pub open spec fn launch_header_rule(
        first: Option<&[u8]>, second: Option<&[u8]>, result: Result<Option<u64>, ()>,
    ) -> bool {
        let cursor = if first is Some { crate::decimal_cursor::decoded_decimal_bytes(first->Some_0@) } else { None };
        match result {
            Ok(None) => first is None && second is None,
            Ok(Some(position)) => second is None && cursor == Some(position),
            Err(()) => second is Some || (first is Some && cursor is None),
        }
    }

    pub open spec fn launch_problem_rule(problem: LaunchProblem, result: (u16, Option<u64>)) -> bool {
        match problem {
            LaunchProblem::Erasing => result == (403, None),
            LaunchProblem::Missing => result == (404, None),
            LaunchProblem::Invalid => result == (400, None),
            LaunchProblem::BeyondHead(head) => result == (400, Some(head)),
            LaunchProblem::Unavailable => result == (503, None),
        }
    }

    pub open spec fn companion_paused_rule(status: CompanionSandboxStatus) -> bool {
        status is Pausing || status is Paused
    }

    pub open spec fn approval_url_rule(url: ApprovalOrigin) -> bool {
        (url.scheme@, url.path@, url.username@.len()) == ("https"@, "/"@, 0)
            && url.host is Some && url.password is None && url.query is None && url.fragment is None
    }

    pub open spec fn approval_character_rule(value: char) -> bool {
        let code = value as u32;
        &&& 0x21 <= code
        &&& (code < 0x7f || 0xa0 < code)
        &&& (code < 0x2000 || 0x200a < code)
        &&& code != 0x5c && code != 0x1680 && code != 0x2028 && code != 0x2029
        &&& code != 0x202f && code != 0x205f && code != 0x3000
    }

    pub open spec fn approval_header_rule(
        requested: bool, authorized: bool, origin: Option<&str>, result: ApprovalHeader,
    ) -> bool {
        match result {
            ApprovalHeader::Absent => !requested,
            ApprovalHeader::Observe => requested && (!authorized || origin is None),
            ApprovalHeader::Review => requested && authorized && origin is Some,
        }
    }

    pub open spec fn approval_inbox_rule(
        requested: bool, authorized: bool, origin: Option<&str>, event: ApprovalEvent, result: ApprovalProjection,
    ) -> bool {
        match result {
            ApprovalProjection::Keep => event is Other || (requested && event is Resolved),
            ApprovalProjection::Refuse => !requested && !(event is Other),
            ApprovalProjection::ShowInbox => requested && event is Requested && authorized && origin is Some,
            ApprovalProjection::ClearInbox => requested && event is Requested && (!authorized || origin is None),
        }
    }

    pub open spec fn approval_binding_rule(rows: usize, requested: bool, result: ApprovalBinding) -> bool {
        match result {
            ApprovalBinding::Empty => rows == 0,
            ApprovalBinding::Command => rows > 0 && !requested,
            ApprovalBinding::Message => rows > 0 && requested,
        }
    }

    pub open spec fn approval_payload_rule(used: usize, item: usize, rows: usize, maximum: usize, result: ApprovalPayload) -> bool {
        let fits = used + item + 1 <= maximum;
        match result {
            ApprovalPayload::Report => fits,
            ApprovalPayload::Reject => !fits && rows == 0,
            ApprovalPayload::Stop => !fits && rows > 0,
        }
    }

    pub open spec fn approval_next_rule(after: Option<u64>, through: u64, last: Option<u64>) -> Option<u64> {
        match last {
            Some(position) if position < through => Some(position),
            None if after is Some && after->Some_0 < through => after,
            _ => None,
        }
    }

    pub open spec fn approval_identity_rule(agent: &str, captured: &str, observed_agent: &str, observed: &str) -> bool {
        (agent@, captured@) == (observed_agent@, observed@)
    }

    pub open spec fn approval_turn_rule(turn: u64, rows: usize, sequence: u64, started: Option<u64>) -> bool {
        rows == 1 && started == Some(sequence) && turn == sequence
    }

    pub open spec fn approval_read_path_rule(buffered: bool, result: ApprovalReader) -> bool {
        match result {
            ApprovalReader::SingleFence => buffered,
            ApprovalReader::Window => !buffered,
        }
    }

    pub open spec fn approval_active_turn_rule(
        active: Option<u64>, head: u64, reader: ApprovalReader, result: ApprovalTurnRead,
    ) -> bool {
        let readable = active is Some && (reader is SingleFence || 0 < active->Some_0 <= head);
        match result {
            ApprovalTurnRead::Empty => active is None,
            ApprovalTurnRead::Read(turn) => readable && active == Some(turn),
            ApprovalTurnRead::Invalid => active is Some && !readable,
        }
    }

    pub open spec fn approval_retained_rule<T>(requested: bool, value: Option<T>) -> Option<T> {
        if !requested || value is None { None } else { Some(value->Some_0) }
    }

    pub open spec fn approval_visibility_rule(
        kind: ApprovalOutput, exit_codes: bool, output: bool, result: ApprovalVisibility,
    ) -> bool {
        match result {
            ApprovalVisibility::Hide => (kind is ExitCode && !exit_codes) || (kind is ToolOutput && !output),
            ApprovalVisibility::OmitToolContent => kind is ToolUpdate && !output,
            ApprovalVisibility::Keep => kind is Other || (kind is ExitCode && exit_codes)
                || ((kind is ToolOutput || kind is ToolUpdate) && output),
        }
    }

    pub open spec fn binding_response_rule(submission: bool, error: BindingFailure, result: BindingResponse) -> bool {
        match result {
            BindingResponse::Paused => error is Paused,
            BindingResponse::Capacity => error is Capacity,
            BindingResponse::Conceal => error is Missing || error is Forbidden,
            BindingResponse::GenerationChanged => error is Conflict && submission,
            BindingResponse::Preparing => error is Conflict && !submission,
            BindingResponse::Unavailable => error is Other,
        }
    }

    pub open spec fn provider_refusal_rule(error: ProviderRefusal, result: (u16, Option<u16>)) -> bool {
        let retry = match error {
            ProviderRefusal::AdmissionPaused => Some(60u16),
            ProviderRefusal::NotReady => Some(2u16),
            ProviderRefusal::SenderUnavailable => Some(5u16),
            ProviderRefusal::Unavailable => Some(1u16),
            _ => None,
        };
        result.1 == retry && match result.0 {
            403 => error is Forbidden || error is SenderInvalid,
            400 => error is Invalid,
            422 => error is SenderUnsupported,
            429 => error is NotReady,
            503 => error is AdmissionPaused || error is SenderUnavailable || error is Unavailable,
            _ => false,
        }
    }

    pub open spec fn setup_decision_rule<T>(observation: Result<Option<&T>, SetupFailure>, result: SetupDecision) -> bool {
        match result {
            SetupDecision::Deliver => observation is Ok && observation->Ok_0 is Some,
            SetupDecision::Retained => observation is Ok && observation->Ok_0 is None,
            SetupDecision::Erasing => observation is Err && observation->Err_0 is Erasing,
            SetupDecision::Forbidden => observation is Err && observation->Err_0 is Forbidden,
            SetupDecision::Unavailable => observation is Err && observation->Err_0 is Other,
        }
    }

    pub open spec fn context_event_rule(envelope: u16, activity: Option<u64>, event: Option<&str>, result: Option<&str>) -> bool {
        if envelope == 1 && activity == Some(1) { result == event } else { result is None }
    }

    pub open spec fn binding_admission_rule(error: BindingAdmissionFailure, result: BindingAdmission) -> bool {
        match result {
            BindingAdmission::KeyConflict => error is KeyConflict,
            BindingAdmission::Missing => error is LedgerMissing || error is AccessMissing || error is StoreMissing,
            BindingAdmission::NotAdmissible => error is NotAdmissible,
            BindingAdmission::Retry => error is Conflict || error is KnownAborted,
            BindingAdmission::Other => error is Other,
        }
    }

    pub open spec fn retained_conflict_rule<T, E>(observation: Result<Option<&T>, &E>, result: RetainedConflict) -> bool {
        match result {
            RetainedConflict::KeyReused => observation is Ok && observation->Ok_0 is Some,
            RetainedConflict::OrdinaryConflict => observation is Ok && observation->Ok_0 is None,
            RetainedConflict::ReadFailure => observation is Err,
        }
    }

    pub open spec fn binding_context_read_rule<S, C>(
        setup: Option<&S>, credential: Option<&C>, buffered: bool, result: BindingContextRead,
    ) -> bool {
        let setup_ready = setup is Some && credential is Some;
        let retained = if !buffered { RetainedRead::Direct } else { RetainedRead::Buffered };
        match result {
            BindingContextRead::Setup(next) => setup_ready && next == retained,
            BindingContextRead::Retained(next) => !setup_ready && next == retained,
        }
    }

    pub open spec fn control_read_rule<C, D, Q>(
        caller: Option<&C>, credential: Option<&D>, mutation: bool, query: Option<&Q>, result: ControlRead,
    ) -> bool {
        let authorized = caller is Some && (!mutation || credential is Some);
        match result {
            ControlRead::Unauthenticated => !authorized,
            ControlRead::Query => authorized && query is None,
            ControlRead::Permit => authorized && query is Some,
        }
    }

    pub open spec fn control_text(text: &str) -> bool {
        nonblank_response_text(text) && text.spec_bytes().len() <= 256
            && forall|i: int| 0 <= i < text@.len() ==> 32 <= (#[trigger] text@[i]) as u32 && ! (127 <= text@[i] as u32 <= 159)
    }

    pub open spec fn control_header_rule(first: Option<&[u8]>, second: Option<&[u8]>) -> bool {
        !(first is None || second is Some)
    }

    pub open spec fn control_key_rule(first: Option<&str>, result: Option<&str>) -> bool {
        if first is Some && control_text(first->Some_0) { result == first } else { result is None }
    }

    pub open spec fn control_coordinates_rule(
        turn: u64, revision: u64, agent: &str, response: &str, result: ControlCoordinates,
    ) -> bool {
        let turn_ok = 0 < turn <= i64::MAX as u64;
        let revision_ok = 0 < revision <= i64::MAX as u64;
        match result {
            ControlCoordinates::Turn => !turn_ok,
            ControlCoordinates::Revision => turn_ok && !revision_ok,
            ControlCoordinates::Agent => turn_ok && revision_ok && !control_text(agent),
            ControlCoordinates::Response => turn_ok && revision_ok && control_text(agent) && !control_text(response),
            ControlCoordinates::Accepted => turn_ok && revision_ok && control_text(agent) && control_text(response),
        }
    }

    pub open spec fn control_origin_rule(command: ControlCommand) -> bool {
        command is ResolveApproval
    }

    pub open spec fn queued_distinct_rule(source: &str, active: &str) -> bool {
        source@ != active@
    }

    pub open spec fn queued_limit_rule(after: Option<u64>, limit: Option<usize>, result: Option<usize>) -> bool {
        let count = limit.unwrap_or(4);
        let valid = (after is None || 1 <= after->Some_0 <= i64::MAX as u64) && 1 <= count <= 4;
        if valid { result == Some(count) } else { result is None }
    }

    pub open spec fn queued_row_rule(after: Option<u64>, order: u64) -> bool {
        order != 0 && (after is None || order > after->Some_0)
    }

    pub open spec fn queued_cursor_rule(last: Option<u64>, next: Option<u64>) -> Option<u64> {
        match next { None => None, Some(_) => last }
    }

    pub open spec fn queued_eligibility_rule(requested: bool, eligible: bool) -> Option<bool> {
        if requested { Some(eligible) } else { None }
    }

    pub open spec fn control_body_rule(kind: ControlBodyKind, result: Option<u16>) -> bool {
        match result {
            None => kind is Decoded,
            Some(code) => (code == 400 && kind is Json) || (code == 422 && kind is Data),
        }
    }

    pub open spec fn send_now_preference_rule(field: Seq<u8>) -> bool {
        forall|i: int| 0 <= i < field.len() ==> #[trigger] field[i] != b'"'
    }

    pub open spec fn receipt_path_rule(path: Option<&str>, method: &str, result: ReceiptPath) -> bool {
        let lookup = path is Some && path->Some_0@ == "/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup"@;
        match result {
            ReceiptPath::Other => !lookup,
            ReceiptPath::Private => lookup && method@ != "POST"@,
            ReceiptPath::Timed => lookup && method@ == "POST"@,
        }
    }

    pub open spec fn receipt_completion_rule<T>(remaining: u128, reply: Option<&T>) -> bool {
        !(remaining == 0 || reply is None)
    }

    pub open spec fn receipt_budget_rule(remaining: Option<u128>, maximum: u128, result: ReceiptDeadlineChoice) -> bool {
        match result {
            ReceiptDeadlineChoice::Ingress => remaining is Some && remaining->Some_0 <= maximum,
            ReceiptDeadlineChoice::Data => remaining is None || remaining->Some_0 > maximum,
        }
    }

    pub open spec fn receipt_command_rule(command: ControlCommand) -> bool {
        !(command is Steer || command is ResolveApproval)
    }

    pub open spec fn receipt_refusal_rule<D,Q>(
        enabled: bool, input: bool, source: Option<BindingSource>, credential: Option<&D>,
        query: Option<&Q>, result: ReceiptRefusal,
    ) -> bool {
        let authenticated = source is Some && credential is Some;
        let available = enabled && authenticated;
        match result {
            ReceiptRefusal::Missing => !enabled,
            ReceiptRefusal::Authentication => enabled && !authenticated,
            ReceiptRefusal::Forbidden => available && input && source == Some(BindingSource::Binding),
            ReceiptRefusal::Query => available && !input && query is None,
            ReceiptRefusal::Admit => available && if input { source != Some(BindingSource::Binding) } else { query is Some },
        }
    }

    pub open spec fn receipt_key_rule(first: Option<&str>, second: Option<&[u8]>, result: Option<&str>) -> bool {
        match result {
            None => first is None || second is Some,
            Some(key) => first == Some(key) && second is None,
        }
    }

    pub open spec fn receipt_observation_rule<T>(
        source: BindingSource, observation: Result<Option<&T>, ReceiptError>, result: ReceiptObservation,
    ) -> bool {
        let revoked = observation is Err && observation->Err_0 is Revoked && source is Independent;
        match result {
            ReceiptObservation::Admitted => observation is Ok && observation->Ok_0 is Some,
            ReceiptObservation::Unknown => observation is Ok && observation->Ok_0 is None,
            ReceiptObservation::Unauthenticated => revoked,
            ReceiptObservation::Refusal => observation is Err && !revoked,
        }
    }

    pub open spec fn receipt_after_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
        let decoded = crate::decimal_cursor::decoded_decimal_bytes(bytes);
        if decoded is Some && 1 <= decoded->Some_0 <= i64::MAX as u64 {
            result == decoded
        } else {
            result is None
        }
    }

    pub open spec fn input_receipt_rule<T>(event: Option<&T>, read_only: bool, result: InputReceipt) -> bool {
        match result {
            InputReceipt::ExternalEvent => event is Some,
            InputReceipt::ReadOnly => event is None && read_only,
            InputReceipt::Legacy => event is None && !read_only,
        }
    }

    pub open spec fn interruption_text_rule(text: &str, limit: usize) -> bool {
        nonblank_response_text(text) && text.spec_bytes().len() <= limit
    }

    pub open spec fn interruption_result_rule<T>(observed: Result<&T, InterruptionFailure>, result: InterruptionResult) -> bool {
        match result {
            InterruptionResult::Accepted => observed is Ok,
            InterruptionResult::Stale => observed is Err && observed->Err_0 is NotAdmitted,
            InterruptionResult::Unsupported => observed is Err && observed->Err_0 is CapabilityUnsupported,
            InterruptionResult::Refused => observed is Err && observed->Err_0 is Admission,
        }
    }

    pub open spec fn response_read_policy_rule(policy: ReadPolicy) -> bool {
        !(policy is RetainedOutput)
    }

    pub open spec fn review_limit_rule(limit: Option<usize>, maximum: usize) -> Option<usize> {
        match limit {
            None if maximum > 0 => Some(maximum),
            Some(count) if 1 <= count <= maximum => Some(count),
            _ => None,
        }
    }

    pub open spec fn submission_body_rule<C, T>(
        caller: Option<C>, body: Result<T, ()>, result: Result<(C, T), SubmissionProblem>,
    ) -> bool {
        match result {
            Ok((auth, value)) => caller == Some(auth) && body == Ok(value),
            Err(SubmissionProblem::Credential) => caller is None,
            Err(SubmissionProblem::Json) => caller is Some && body is Err,
            _ => false,
        }
    }

    pub open spec fn submission_key_rule<'a>(
        first: Option<Result<&'a str, ()>>, second: Option<&[u8]>,
    ) -> Result<Option<&'a str>, SubmissionProblem> {
        match (first, second) {
            (_, Some(_)) => Err(SubmissionProblem::DuplicateKey),
            (Some(Err(_)), None) => Err(SubmissionProblem::Key),
            (Some(Ok(text)), None) => Ok(Some(text)),
            (None, None) => Ok(None),
        }
    }

    pub open spec fn submission_path_rule<A, E>(
        source: BindingSource, event: Option<&E>, generation: Option<Option<u64>>, alias: Option<A>,
        conversation: Option<&E>, key: Option<&str>, minimal: bool,
        result: Result<SubmissionPath<A>, SubmissionProblem>,
    ) -> bool {
        let binding = source is Binding;
        let permitted = generation is None
            || (binding && generation->Some_0 is Some && generation->Some_0->Some_0 > 0);
        let receipt = alias is Some && key is Some && minimal;
        match result {
            Err(SubmissionProblem::Event) => !binding && event is Some,
            Err(SubmissionProblem::Generation) => !permitted && (binding || event is None),
            Ok(SubmissionPath::Binding { generation: selected, parse_alias }) =>
                binding && permitted && selected == generation.unwrap_or(None)
                    && (if conversation is Some { parse_alias is None } else { parse_alias == alias }),
            Ok(SubmissionPath::Minimal) => !binding && event is None && permitted && receipt,
            Ok(SubmissionPath::Stream) => !binding && event is None && permitted && !receipt,
            _ => false,
        }
    }

    pub open spec fn submission_alias_rule(url: &str, selected: &str) -> bool {
        url@ == selected@
    }

    pub open spec fn submission_revision_rule<E>(event: Option<&E>, revision: Option<u64>) -> Option<u64> {
        match (event, revision) {
            (Some(_), Some(id)) => Some(id),
            _ => None,
        }
    }

    pub open spec fn submission_failure_rule<E>(
        source: BindingSource, failure: SubmissionFailure, event: Option<&E>,
        revision: Option<u64>, key: Option<&str>, result: SubmissionRefusal,
    ) -> bool {
        let binding = source is Binding;
        let recovery = event is Some && revision is None;
        match result {
            SubmissionRefusal::ReplaySender => binding && failure is KeyConflict && recovery,
            SubmissionRefusal::RetainedConflict => binding && failure is KeyConflict && !recovery,
            SubmissionRefusal::KeyConflict => !binding && failure is KeyConflict,
            SubmissionRefusal::Binding => binding && !(failure is KeyConflict),
            SubmissionRefusal::Aborted => !binding && failure is RolledBack && key is Some,
            SubmissionRefusal::Personal => !binding && !(failure is KeyConflict)
                && (!(failure is RolledBack) || key is None),
        }
    }

    pub open spec fn minimal_receipt_rule<'a>(
        position: Option<Ordering>, response: Option<&'a str>,
    ) -> Result<&'a str, MinimalReceiptFailure> {
        match (position, response) {
            (None, Some(id)) | (Some(Ordering::Less), Some(id)) => Ok(id),
            (None, None) | (Some(Ordering::Less), None) => Err(MinimalReceiptFailure::MissingResponse),
            _ => Err(MinimalReceiptFailure::Expired),
        }
    }

    pub open spec fn submission_envelope_rule(status: u16) -> (&'static str, Option<&'static str>) {
        let kind = if status / 100 == 5 { "server_error" } else { "invalid_request_error" };
        (kind, if status == 429 || status == 503 { Some("1") } else { None })
    }

    pub open spec fn read_action_rule<C, E>(failure: ResponseReadFailure<C, E>, result: ReadAction<C, E>) -> bool {
        match result {
            ReadAction::Command(error) => failure == ResponseReadFailure::Command(error),
            ReadAction::Read(error) => failure == ResponseReadFailure::Header(error)
                || failure == ResponseReadFailure::Source(error)
                || failure == ResponseReadFailure::Release(error)
                || (match failure { ResponseReadFailure::SourceAndRelease { release, .. } => release == error, _ => false }),
            ReadAction::Page => failure is Pagination,
            ReadAction::Review => failure is ReviewRequired,
            ReadAction::Deadline => failure is Deadline,
            ReadAction::Expired => failure is Expired,
            ReadAction::Server => failure is Receipt || failure is Projection,
        }
    }

    pub open spec fn read_stream_code_rule<C, E>(failure: &ResponseReadFailure<C, E>) -> &'static str {
        match failure {
            ResponseReadFailure::ReviewRequired => "response_review_required",
            _ => "response_observation_unavailable",
        }
    }

    pub open spec fn read_disclosure_rule(fault: ReadFault, result: ReadDisclosure) -> bool {
        match result {
            ReadDisclosure::Missing => fault is Missing,
            ReadDisclosure::Review => fault is Mismatch,
            ReadDisclosure::Unavailable => !(fault is Missing || fault is Mismatch),
        }
    }

    pub open spec fn source_observation_rule<E>(fault: ReadFault, error: E, result: Result<E, ()>) -> bool {
        (result == Err(()) && fault is Mismatch) || (result == Ok(error) && !(fault is Mismatch))
    }

    pub open spec fn read_advanced_rule(source: Option<ReadFault>) -> bool {
        source is Some && source->Some_0 is Advanced
    }

    pub open spec fn read_recovery_rule(fault: ReadFault, lost: Option<bool>) -> bool {
        lost is Some && lost->Some_0 && fault is Dependency
    }

    pub open spec fn read_review_rule<T>(observed: (bool, Option<T>)) -> Result<Option<T>, ()> {
        match observed {
            (false, original) => Ok(original),
            (true, _) => Err(()),
        }
    }

    pub open spec fn read_category_rule(fault: ReadFault, fallback: &'static str) -> &'static str {
        if fault is Integrity { "integrity" }
        else if fault is Advanced { "capture_advanced" }
        else { fallback }
    }

    pub open spec fn read_custody_rule(lost: Option<bool>) -> &'static str {
        if lost is None { "none" }
        else if lost->Some_0 { "lost" }
        else { "held" }
    }

    pub open spec fn sender_route_rule<R, E>(router: Option<R>, event: Option<E>) -> Option<(R,E)> {
        match (router, event) {
            (Some(r), Some(e)) => Some((r, e)),
            _ => None,
        }
    }

    pub open spec fn sender_observation_rule<T>(stored: Option<T>) -> Result<T, ()> {
        match stored {
            Some(value) => Ok(value),
            None => Err(()),
        }
    }

    pub open spec fn sender_prefix_rule<T>(content: Seq<T>, leading: T, result: Seq<T>) -> bool {
        result.len() == content.len() + 1 && result[0] == leading
            && forall|i: int| 0 <= i < content.len() ==> #[trigger] result[i+1] == content[i]
    }

    pub open spec fn receipt_read_rule(
        original: ResponseReceipt<'_>, current: ResponseReceipt<'_>, review: bool, result: ReceiptRead,
    ) -> bool {
        let same_response = match (original.response, current.response) {
            (None, None) => true,
            (Some(left), Some(right)) => left@ == right@,
            _ => false,
        };
        let same = original.command@ == current.command@ && original.agent@ == current.agent@
            && same_response && original.admitted@ == current.admitted@
            && original.order == current.order && original.cursor == current.cursor;
        match result {
            ReceiptRead::Mismatch => !same,
            ReceiptRead::Review => same && review,
            ReceiptRead::Continue => same && !review,
        }
    }

    pub open spec fn same_dispatch(
        buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>,
    ) -> bool {
        match (buffered, current) {
            (None, None) => true,
            (Some(a), Some(b)) => a.agent@ == b.agent@ && a.command@ == b.command@
                && a.operation == b.operation && a.fence == b.fence && a.turn == b.turn
                && a.fenced_at@ == b.fenced_at@,
            _ => false,
        }
    }

    pub open spec fn binding_release_rule(
        buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>, result: BindingRelease,
    ) -> bool {
        match result {
            BindingRelease::Send => same_dispatch(buffered, current),
            BindingRelease::Refresh => buffered is None && current is Some,
            BindingRelease::Review => buffered is Some && !same_dispatch(buffered, current),
        }
    }

    pub open spec fn binding_refresh_rule(
        prepare: bool, first: bool, buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>,
    ) -> bool {
        (current is Some || !(prepare && first))
            && (buffered is None || same_dispatch(buffered, current))
    }

    pub open spec fn legacy_start_rule(after: Option<u64>, count: u64) -> Option<u64> {
        let next = match after { None => 0int, Some(value) => value as int + 1 };
        if next <= count { Some(next as u64) } else { None }
    }

    pub open spec fn frame_id_rule(kind: &str, number: Option<u64>, result: ResponseFrameId) -> bool {
        match result {
            ResponseFrameId::Unnumbered => kind@ == "error"@,
            ResponseFrameId::Number(n) => kind@ != "error"@ && number == Some(n),
            ResponseFrameId::Invalid => kind@ != "error"@ && number is None,
        }
    }

    pub open spec fn observation_notice_rule(code: &str, result: ObservationNotice) -> bool {
        match result {
            ObservationNotice::Review => code@ == "response_review_required"@,
            ObservationNotice::Pagination => code@ == "response_pagination_required"@,
            ObservationNotice::Ended => code@ != "response_review_required"@ && code@ != "response_pagination_required"@,
        }
    }

    pub open spec fn response_page_entry_rule(
        count: usize, used: usize, size: usize, limit: usize, result: ResponsePageEntry,
    ) -> bool {
        let space = used as int + size as int;
        match result {
            ResponsePageEntry::TooLarge => size > limit,
            ResponsePageEntry::NextPage => size <= limit && (count >= 200 || space > limit),
            ResponsePageEntry::Add(bytes) => count < 200 && space <= limit && bytes == space,
        }
    }

    pub open spec fn response_page_seen_rule(more: bool, through: u64, head: u64) -> bool {
        (through == head) && !more
    }

    pub open spec fn replay_opening_rule<T>(enabled: bool, observed: Option<T>, known_bound: Option<bool>, result: ReplayOpening) -> bool {
        let shared = enabled && observed is Some;
        match result {
            ReplayOpening::Probe => shared && known_bound == Some(true),
            ReplayOpening::Queued => known_bound == Some(false),
            ReplayOpening::Shared => shared && known_bound is None,
            ReplayOpening::Preflight => !shared && known_bound != Some(false),
        }
    }

    pub open spec fn replay_format_rule(paged: bool, indexed: bool) -> bool {
        !(!paged && !indexed)
    }

    pub open spec fn observation_failure_rule(failed: bool, code: &'static str) -> Option<&'static str> {
        match failed {
            false => Some(code),
            true => None,
        }
    }

    pub open spec fn replay_fallback_rule<T>(observation: Option<&T>, personal: bool, enabled: bool) -> bool {
        (personal && enabled) && observation is None
    }

    pub open spec fn agent_read_refusal_rule(fault: AgentReadFault, result: AgentRefusal) -> bool {
        match result {
            AgentRefusal::Missing => fault is Missing || fault is Forbidden || fault is AccessMissing
                || fault is AccessDenied || fault is UnsafeShare || fault is StoreMissing || fault is NotMember,
            AgentRefusal::History => fault is Corrupt,
            AgentRefusal::BeyondHead => fault is InvalidPage,
            AgentRefusal::Unavailable => fault is Other,
            _ => false,
        }
    }

    pub open spec fn cursor_refusal_rule(fault: CursorRefusal, result: AgentRefusal) -> bool {
        match result {
            AgentRefusal::Cursor => fault is Malformed,
            AgentRefusal::Incarnation => fault is WrongIncarnation,
            AgentRefusal::BeyondHead => fault is BeyondHead,
            _ => false,
        }
    }

    pub open spec fn agent_http_rule(error: AgentRefusal, result: Option<u16>) -> bool {
        match result {
            None => error is LiveCapacity || error is LiveUnavailable,
            Some(400) => error is Query || error is Cursor || error is BeyondHead,
            Some(404) => error is Missing,
            Some(409) => error is Incarnation || error is ExternalApprovalCapability,
            Some(503) => error is History || error is Unavailable,
            _ => false,
        }
    }

    pub open spec fn denied_frame_rule(live: bool, wake: bool, failed: bool, result: DeniedFrame) -> bool {
        match result {
            DeniedFrame::Stop => !live || (wake && failed),
            DeniedFrame::Recheck => live && !wake,
            DeniedFrame::Resume => live && wake && !failed,
        }
    }

    pub open spec fn terminal_trace_rule<C, T>(terminal: Option<(C, C)>, observer: Option<T>) -> Option<((C, C), T)> {
        match (terminal, observer) {
            (Some(pair), Some(port)) => Some((pair, port)),
            _ => None,
        }
    }

    pub open spec fn agent_problem_rule(error: AgentRefusal, result: (&'static str, &'static str)) -> bool {
        let code = result.0@;
        let message = result.1@;
        match error {
            AgentRefusal::LiveCapacity => code == "relay_observer_capacity_exhausted"@ && message == "Agent observation capacity is temporarily unavailable."@,
            AgentRefusal::LiveUnavailable => code == "agent_owner_unavailable"@ && message == "Agent observation capacity is temporarily unavailable."@,
            AgentRefusal::Query => code == "invalid_agent_events_query"@ && message == "Supply the documented Agent event query exactly once per field."@,
            AgentRefusal::Cursor => code == "invalid_agent_cursor"@ && message == "Supply a valid cursor from this Agent event API."@,
            AgentRefusal::Incarnation => code == "agent_incarnation_changed"@ && message == "The cursor does not belong to this Agent incarnation."@,
            AgentRefusal::BeyondHead => code == "agent_cursor_beyond_head"@ && message == "The cursor exceeds this Agent's durable history head."@,
            AgentRefusal::History => code == "agent_history_unavailable"@ && message == "The requested Agent history cannot be verified."@,
            AgentRefusal::Unavailable => code == "agent_read_unavailable"@ && message == "Agent history is temporarily unavailable."@,
            AgentRefusal::Missing => code == "agent_not_found"@ && message == "The Agent is unavailable to this caller."@,
            AgentRefusal::ExternalApprovalCapability => code == "external_approval_capability_required"@ && message == "This conversation requires external approval support. Reload with a compatible client."@,
        }
    }

    pub open spec fn seen_metadata_rule(left: Seq<&str>, right: Seq<&str>) -> bool {
        left.len() == right.len() && forall|i: int| 0 <= i < left.len() ==> #[trigger] left[i]@ == right[i]@
    }

    pub open spec fn seen_reading_rule(
        old: SeenCommand<'_>, old_head: SeenHeader<'_>, new: SeenCommand<'_>, new_head: SeenHeader<'_>,
    ) -> bool {
        let deferred = match (old.deferred, new.deferred) {
            (None, None) => true,
            (Some(a), Some(b)) => a@ == b@,
            _ => false,
        };
        let coordinates = old_head.agent@ == new_head.agent@ && old_head.created_at@ == new_head.created_at@
            && old_head.generation == new_head.generation && old_head.active == new_head.active
            && old_head.head == new_head.head;
        let status = old.status == new.status && old.queue_deadline@ == new.queue_deadline@
            && old.turn == new.turn && old.observed == new.observed
            && old.delivery == new.delivery && old.failure == new.failure && old.review == new.review;
        coordinates && status && deferred && seen_metadata_rule(old.metadata@, new.metadata@)
            && receipt_read_rule(old.receipt, new.receipt, false, ReceiptRead::Continue)
            && same_dispatch(old.dispatch, new.dispatch)
    }

    pub open spec fn output_cursor_rule(field: Option<Option<(&str, Option<u64>)>>, result: OutputCursor) -> bool {
        let supplied = field is Some && field->Some_0 is Some;
        let parsed = field->Some_0->Some_0;
        let valid = supplied && parsed.1 is Some;
        let indexed = valid && parsed.0@ == "indexed"@;
        let legacy = valid && parsed.0@ == "legacy"@ && parsed.1->Some_0 <= usize::MAX as u64;
        match result {
            OutputCursor::Initial => field is None,
            OutputCursor::Indexed(n) => indexed && parsed.1 == Some(n),
            OutputCursor::Legacy(n) => legacy && parsed.1 == Some(n as u64),
            OutputCursor::Invalid => field is Some && !indexed && !legacy,
        }
    }

    pub open spec fn legacy_output_rule(start: usize, count: usize, result: Option<OutputSpan>) -> bool {
        match result {
            None => start > count,
            Some(page) => start <= count && page.next <= count && page.next <= start as int + 1
                && (page.next == count || page.next == start as int + 1)
                && (page.more == (page.next < count)),
        }
    }

    pub open spec fn output_budget_rule(bytes: Option<usize>, limit: usize) -> bool {
        bytes is Some && bytes->Some_0 as int + 2048 <= limit as int
    }

    pub open spec fn retained_hex_digit(byte: u8) -> bool {
        (48 <= byte <= 57) || (65 <= byte <= 70) || (97 <= byte <= 102)
    }

    pub open spec fn retained_id_rule(id: Seq<u8>) -> bool {
        id.len() == 73 && id[0] == 114 && id[1] == 101 && id[2] == 116
            && id[3] == 97 && id[4] == 105 && id[5] == 110 && id[6] == 101 && id[7] == 100 && id[8] == 95
            && forall|i: int| 9 <= i < 73 ==> retained_hex_digit(#[trigger] id[i])
    }

    pub open spec fn retained_page_rule<T>(binding: Option<&T>, cursor: Option<&str>) -> bool {
        !(binding is None && cursor is Some)
    }

    pub open spec fn response_query_rule(suffix: Option<&str>, result: ResponseQuery) -> bool {
        match result {
            ResponseQuery::Events => suffix is Some && suffix->Some_0@ == "events"@,
            ResponseQuery::Output => suffix is Some && suffix->Some_0@ == "output"@,
            ResponseQuery::Retrieve => suffix is None
                || (suffix->Some_0@ != "events"@ && suffix->Some_0@ != "output"@),
        }
    }

    pub open spec fn retrieve_query_rule(fields: Option<usize>) -> bool {
        fields == Some(0)
    }

    pub open spec fn page_retry_rule<T,E>(
        available: bool, observation: Option<&T>, failure: PageRetryHint<E>, result: PageRetry<E>,
    ) -> bool {
        let release = match failure {
            PageRetryHint::Release(error) | PageRetryHint::Header(error) => Some(error),
            PageRetryHint::SourceAndRelease { source, release } =>
                if source is Advanced || source is Dependency { Some(release) } else { None },
            _ => None,
        };
        let resume = observation is Some && failure is LedgerUnavailable;
        let recapture = match failure {
            PageRetryHint::Source(fault) => fault is Advanced,
            _ => false,
        };
        match result {
            PageRetry::Stop => !available || (release is None && !resume && !recapture),
            PageRetry::Recover(error) => available && release == Some(error),
            PageRetry::Resume => available && resume,
            PageRetry::Recapture => available && recapture,
        }
    }

    pub open spec fn diagnostic_delivery_rule(recorded: bool, recovery: Option<&str>, result: DiagnosticDelivery) -> bool {
        match result {
            DiagnosticDelivery::Closing => recovery is None,
            DiagnosticDelivery::First => recovery is Some && !recorded,
            DiagnosticDelivery::Ignore => recovery is Some && recorded,
        }
    }

    pub open spec fn diagnostic_site_rule(stage: &str, category: &str) -> bool {
        stage@ == "source_projection"@ && category@ == "integrity"@
    }

    pub open spec fn diagnostic_cursor_rule(after: Option<u64>) -> u64 {
        if after is None { 0 }
        else if after->Some_0 == u64::MAX { u64::MAX }
        else { (after->Some_0 + 1) as u64 }
    }

    pub open spec fn diagnostic_method_rule(post: bool) -> &'static str {
        match post {
            true => "POST",
            false => "GET",
        }
    }

    pub open spec fn diagnostic_fields_rule(source: DiagnosticSource, result: DiagnosticFields) -> bool {
        let stage = result.stage@;
        let category = result.category@;
        let original = match source {
            DiagnosticSource::Command(label) => stage == "command_read"@ && category == label@,
            DiagnosticSource::Header(label) => stage == "header_read"@ && category == label@,
            DiagnosticSource::Source(label) | DiagnosticSource::Both(label, _) =>
                category == label@ && (if label@ == "capture_advanced"@ { stage == "capture_open"@ } else { stage == "source_projection"@ }),
            DiagnosticSource::Release(label) => stage == "refresh_authorization"@ && category == label@,
            DiagnosticSource::Receipt => stage == "receipt_check"@ && category == "receipt_mismatch"@,
            DiagnosticSource::Projection => stage == "source_projection"@ && category == "invalid_projection"@,
            DiagnosticSource::Pagination => stage == "source_projection"@ && category == "pagination_required"@,
            DiagnosticSource::Review => stage == "command_read"@ && category == "response_review_required"@,
            DiagnosticSource::Deadline => stage == "refresh"@ && category == "deadline"@,
            DiagnosticSource::Expired => stage == "refresh_authorization"@ && category == "expired"@,
        };
        original && match source {
            DiagnosticSource::Both(_, release) | DiagnosticSource::Release(release) => result.release == Some(release),
            _ => result.release is None,
        }
    }

    pub open spec fn page_action_rule(state: PageState, result: PageAction) -> bool {
        let cursor = !state.first || !state.prepared || response_page_cursor_rule(state.after, state.last);
        let fresh = state.first && !state.prepared;
        let expected = if state.failed { PageAction::End }
        else if !cursor { PageAction::InvalidCursor }
        else if state.pending > 0 { PageAction::Frame }
        else if state.pagination { PageAction::Pagination }
        else if state.terminal { PageAction::Terminal }
        else if fresh || state.more { PageAction::Refresh }
        else { PageAction::Wait };
        result == expected
    }

    pub open spec fn page_refusal_rule(opening: bool, after: Option<u64>, fault: PageFault, result: bool) -> bool {
        result == ((fault is SourceCursor && (!opening || after is Some)) || (fault is HeaderCursor && !opening))
    }

    pub open spec fn page_reaches_rule(next: u64, sequence: Option<u64>, result: bool) -> bool {
        result == (sequence is Some && next <= sequence->Some_0)
    }

    pub open spec fn page_bounded_rule<T>(observation: Option<&T>, durable: bool, result: bool) -> bool {
        result == !(observation is None && !durable)
    }

    pub open spec fn indexed_offset_rule<T>(cursor: &OutputCursor, index: Option<&T>, result: IndexedOffset) -> bool {
        let offset = match cursor {
            OutputCursor::Initial => Some(0u64),
            OutputCursor::Indexed(n) => Some(*n),
            _ => None,
        };
        match result {
            IndexedOffset::Read(n) => index is Some && offset == Some(n),
            IndexedOffset::Empty => index is None && offset == Some(0),
            IndexedOffset::Invalid => offset is None || (index is None && offset != Some(0)),
        }
    }

    pub open spec fn legacy_offset_rule(cursor: &OutputCursor, result: Option<usize>) -> bool {
        match result {
            Some(n) => (cursor is Initial && n == 0) || (match cursor { OutputCursor::Legacy(x) => *x == n, _ => false }),
            None => !(cursor is Initial) && !(cursor is Legacy),
        }
    }

    pub open spec fn retained_cursor_rule(field: Option<Option<(&[u8], Option<usize>)>>, result: bool) -> bool {
        let valid = field is None || (field->Some_0 is Some
            && field->Some_0->Some_0.1 is Some && retained_id_rule(field->Some_0->Some_0.0@));
        result == valid
    }

    pub open spec fn command_problem_rule<B, F>(fault: CommandFault<B, F>, result: CommandProblem<B, F>) -> bool {
        use CommandFault::*;
        match result {
            CommandProblem::Capacity => fault is LedgerCapacity || fault is InputCapacity,
            CommandProblem::Paused => fault is InputPaused || fault is LedgerPaused,
            CommandProblem::UnsupportedFunding => fault is InputUnsupportedFunding,
            CommandProblem::Funding(reason) => fault == InputFunding(reason),
            CommandProblem::Model => fault is ModelMismatch,
            CommandProblem::Input => fault is InputOther,
            CommandProblem::Renew => fault is Renew,
            CommandProblem::Revoked => fault is Revoked,
            CommandProblem::Missing => fault is LedgerMissing || fault is AccessMissing || fault is MembershipMissing || fault is StoreMissing,
            CommandProblem::Forbidden => fault is AccessForbidden || fault is AccessUnsafeShare,
            CommandProblem::InvalidKey => fault is LedgerInvalid,
            CommandProblem::Full => fault is LedgerFull,
            CommandProblem::Budget(reason) => fault == Budget(reason),
            CommandProblem::OwnerBudget(reset) => fault == OwnerBudget(reset),
            CommandProblem::KeyConflict => fault is LedgerKey,
            CommandProblem::Rejected => fault is LedgerRejected,
            CommandProblem::Conflict => fault is LedgerConflict || fault is LedgerAborted || fault is LedgerStale,
            CommandProblem::Unavailable => fault is LedgerOther || fault is AuthorityUnavailable || fault is AccessRevalidate
                || fault is StoreConflict || fault is StoreCorrupt || fault is StoreUnavailable
                || fault is MembershipUnavailable || fault is AccountDeletion || fault is AccessOther,
        }
    }

    pub open spec fn queued_problem_rule<B, F>(fault: CommandFault<B, F>, result: QueuedProblem) -> bool {
        let conflict = fault is LedgerConflict || fault is LedgerAborted || fault is LedgerStale || fault is LedgerRejected;
        let invalid = fault is LedgerInvalid || fault is InputCapacity || fault is InputPaused || fault is InputOther;
        match result {
            QueuedProblem::Forward => !conflict && !invalid,
            QueuedProblem::Conflict => conflict,
            QueuedProblem::Invalid => invalid,
        }
    }

    pub open spec fn command_evidence_rule(fault: CommandEvidence, result: &'static str) -> bool {
        match fault {
            CommandEvidence::Ledger(code) => result@ == code@,
            CommandEvidence::Unavailable => result@ == "command_authority_unavailable"@,
            CommandEvidence::Renewal => result@ == "session_renewal_required"@,
            CommandEvidence::Revoked => result@ == "command_authority_revoked"@,
            CommandEvidence::StoreConflict => result@ == "resource_snapshot_conflict"@,
            CommandEvidence::StoreCorrupt => result@ == "resource_snapshot_corrupt"@,
            CommandEvidence::StoreUnavailable => result@ == "resource_store_unavailable"@,
            CommandEvidence::MembershipUnavailable => result@ == "membership_unavailable"@,
            CommandEvidence::Revalidation => result@ == "revalidation_required"@,
            CommandEvidence::Deletion => result@ == "account_deletion_in_progress"@,
            CommandEvidence::Access => result@ == "resource_access_refused"@,
            CommandEvidence::Input => result@ == "input_refused"@,
            CommandEvidence::Model => result@ == "model_mismatch"@,
        }
    }

    pub open spec fn funding_response_rule(fault: FundingFault, result: FundingResponse) -> bool {
        match result {
            FundingResponse::Forbidden => fault is Forbidden,
            FundingResponse::Final => !(fault is Forbidden),
        }
    }

    pub open spec fn queue_response_rule<T>(operation: QueueOperation, fault: QueueFault<T>, result: QueueResponse<T>) -> bool {
        match result {
            QueueResponse::Admission(error) => fault == QueueFault::Admission(error),
            QueueResponse::NotAdmitted => fault is NotAdmitted,
            QueueResponse::OwnerHandoff => fault is OwnerRequired && operation is Cancellation,
            QueueResponse::Unavailable => fault is OwnerRequired && operation is Edit,
        }
    }

    pub open spec fn context_status_rule(status: u16, result: (&'static str, &'static str)) -> bool {
        let success = 200 <= status <= 299;
        let reason = match status {
            401 | 403 => "authority_refusal",
            404 => "not_found",
            _ => if success { "retained" } else { "unavailable" },
        };
        result.1@ == reason@ && result.0@ == (if success { "completed" } else { "error" })@
    }

    pub open spec fn context_setup_rule<T>(setup: ContextSetup<T>, result: (&'static str, &'static str)) -> bool {
        let success = setup is Found || setup is Absent;
        result.0@ == (if success { "completed" } else { "error" })@
            && match setup {
                ContextSetup::Absent => result.1@ == "absent"@,
                ContextSetup::Found(_) => result.1@ == "retained"@,
                ContextSetup::Forbidden => result.1@ == "authority_refusal"@,
                ContextSetup::Failed => result.1@ == "unavailable"@,
            }
    }

    pub open spec fn context_reason_rule(outcome: &str, reason: &'static str, result: &'static str) -> bool {
        (outcome@ == "started"@ ==> result@ == "none"@)
            && (outcome@ != "started"@ ==> result@ == reason@)
    }

    pub open spec fn indexed_window_rule(index: Option<u64>, terminal: bool, next: u64, result: Option<IndexedWindow>) -> bool {
        let opening = if index is None { 1int } else { 2int };
        let output = if index is None { 0int } else { index->Some_0 as int };
        let last = opening + output - 1 + (if terminal { 1int } else { 0int });
        let admissible = last < u64::MAX as int && next as int <= last + 1;
        match result {
            None => !admissible,
            Some(window) => admissible && window.last as int == last && match window.read {
                IndexedRead::Opening { count, more } => next < opening && count == opening && more == (last >= opening),
                IndexedRead::Output(offset) => next >= opening && offset < output && offset + opening == next,
                IndexedRead::Terminal => terminal && next == last,
                IndexedRead::Idle => !terminal && next == last + 1,
                IndexedRead::Finished => terminal && next == last + 1,
            },
        }
    }

    pub open spec fn indexed_charge_rule(used: usize, size: usize, limit: usize, result: IndexedCharge) -> bool {
        let total = used as int + size as int;
        match result {
            IndexedCharge::Include(bytes) => bytes == total && total <= limit,
            IndexedCharge::TooLarge => size > limit,
            IndexedCharge::Next => size <= limit && total > limit,
        }
    }

    pub open spec fn indexed_more_rule(sequence: Option<u64>, last: u64, result: bool) -> bool {
        result == (sequence is Some && sequence->Some_0 < last)
    }

    pub open spec fn indexed_seek_rule(offset: u64, total: u64, result: bool) -> bool {
        result == !(total < offset)
    }

    pub open spec fn indexed_midpoint_rule(low: u64, high: u64, result: Option<u64>) -> bool {
        match result {
            None => high <= low,
            Some(point) => low <= point < high && 2 * point as int <= low + high
                && low + high <= 2 * point as int + 1,
        }
    }

    pub open spec fn indexed_probe_rule(low: u64, high: u64, point: u64, offset: u64, count: u64, result: Option<(u64,u64)>) -> bool {
        let inside = low <= point < high;
        match result {
            None => !inside,
            Some((start, end)) => inside && low <= start <= end <= high && end - start < high - low
                && (if count > offset { start == low && end == point } else { start == point + 1 && end == high }),
        }
    }

    pub open spec fn indexed_messages_rule(messages: u64, bytes: u32, result: Option<u64>) -> bool {
        let total = messages as int + if bytes > 0 { 1int } else { 0int };
        match result {
            Some(n) => n == total,
            None => total > u64::MAX as int,
        }
    }

    pub open spec fn hidden_row_rule(before: u64, after: u64, total: u64, result: HiddenRow) -> bool {
        match result {
            HiddenRow::Visible => before < after,
            HiddenRow::VerifyAndFinish => after <= before && before == total,
            HiddenRow::VerifyAndSeek => after <= before && before != total,
        }
    }

    pub open spec fn indexed_message_rule(ordinal: u64, observed: Option<u64>, after: u64, result: bool) -> bool {
        result == (observed == Some(ordinal) && after as int == ordinal as int + 1)
    }

    pub open spec fn message_seek_rule(ordinal: u64, observed: Option<u64>, after: u64, result: bool) -> bool {
        result == (observed == Some(ordinal) && ordinal < after)
    }

    pub open spec fn change_seek_rule(includes_tools: bool, deltas: u64, before: u64, after: u64, result: bool) -> bool {
        result == (includes_tools && deltas > 0 && after == before)
    }

    pub open spec fn change_read_rule<T>(includes_tools: bool, tool: Option<&T>, before: u64, after: u64, result: ChangeRead) -> bool {
        match result {
            ChangeRead::ValidateTool => tool is Some && !includes_tools,
            ChangeRead::Include => (includes_tools || tool is None) && before < after,
            ChangeRead::Verify => !includes_tools && tool is None && after <= before,
            ChangeRead::Skip => includes_tools && after <= before,
        }
    }

    pub open spec fn indexed_advance_rule(from: u64, next: u64, more: bool, result: Result<Option<u64>, ()>) -> bool {
        match result {
            Ok(None) => !more,
            Ok(Some(position)) => more && position == next && from < position,
            Err(()) => more && next <= from,
        }
    }

    pub open spec fn indexed_bytes_rule(bytes: usize, size: usize, limit: usize, result: Result<Option<usize>, ()>) -> bool {
        let total = bytes as int + size as int + 1;
        match result {
            Ok(None) => limit < total <= usize::MAX as int,
            Ok(Some(n)) => n == total && total <= limit,
            Err(()) => total > usize::MAX as int,
        }
    }

    pub open spec fn indexed_tool_changed_rule(old: IndexedTool<'_>, new: IndexedTool<'_>, result: bool) -> bool {
        let same = old.call@ == new.call@ && old.turn == new.turn && old.item == new.item
            && old.start == new.start && old.output == new.output && old.terminal == new.terminal;
        result == !same
    }

    pub open spec fn indexed_tool_start_rule(start: u64, source: u64, result: bool) -> bool {
        result == (start <= source && source <= start)
    }

    pub open spec fn indexed_tool_cut_rule(start: u64, terminal: Option<u64>, source: u64, count: usize, result: Option<usize>) -> bool {
        let finish = terminal == Some(source) && count >= 2;
        match result {
            Some(n) => if start == source { n == 0 } else { finish && n == 2 },
            None => start != source && !finish,
        }
    }

    pub open spec fn indexed_events_rule(before: u64, after: u64, projected: usize, result: bool) -> bool {
        result == (after as int == before as int + projected as int)
    }

    pub open spec fn indexed_frame_number_rule(before: u64, offset: usize, result: Option<u64>) -> bool {
        let position = before as int + 2 + offset as int;
        match result {
            Some(n) => n == position,
            None => position > u64::MAX as int,
        }
    }

    pub open spec fn indexed_final_item_rule(original: u64, recovered: u64, bytes: u32, result: bool) -> bool {
        result == (bytes > 0 && recovered == original)
    }

    pub open spec fn visible_ordinal_rule(tools: bool, item: u64, message: u64, result: u64) -> bool {
        (tools ==> result == item) && (!tools ==> result == message)
    }

    pub open spec fn indexed_unique_rule(count: usize, result: bool) -> bool {
        result == (count > 0 && count <= 1)
    }

    pub open spec fn indexed_metadata_rule<T>(model: Option<&T>, legacy: bool, lost: u64, terminal: Option<u64>, result: IndexedMetadata) -> bool {
        result.unknown_model == !(legacy || model is Some) && match result.lost {
            Some(frames) => terminal is Some && frames == lost && frames != 0,
            None => terminal is None || lost == 0,
        }
    }

    pub open spec fn indexed_delta_rule(before: u64, after: u64, result: bool) -> bool {
        result == !(after <= before)
    }

    pub open spec fn indexed_start_rule(offset: u32, result: bool) -> bool {
        result == !(offset > 0)
    }

    pub open spec fn indexed_terminal_rule(bytes: Option<usize>, limit: usize, result: bool) -> bool {
        result == !(bytes is None || bytes->Some_0 > limit)
    }

    pub open spec fn indexed_kind_rule(status: IndexedStatus, result: &'static str) -> bool {
        (status is Completed ==> result@ == "response.completed"@)
            && (status is Failed ==> result@ == "response.failed"@)
            && (!(status is Completed) && !(status is Failed) ==> result@ == "response.incomplete"@)
    }

    pub open spec fn output_delta_rule(offset: u32, position: Option<usize>, result: OutputDelta) -> bool {
        match result {
            OutputDelta::Open => offset == 0,
            OutputDelta::Append(index) => offset != 0 && position == Some(index),
            OutputDelta::Ignore => offset != 0 && position is None,
        }
    }

    pub open spec fn tool_open_rule(existing: Option<&usize>, result: bool) -> bool {
        result == !(existing is Some)
    }

    pub open spec fn tool_closure_rule(current: &str, updated: &str, result: Option<ToolClosure>) -> bool {
        let eligible = current@ == "in_progress"@ && (updated@ == "completed"@ || updated@ == "failed"@);
        match result {
            None => !eligible,
            Some(close) => eligible && close.status@ == updated@
                && (updated@ == "completed"@ ==> close.kind@ == "response.mcp_call.completed"@)
                && (updated@ == "failed"@ ==> close.kind@ == "response.mcp_call.failed"@),
        }
    }

    pub open spec fn message_finish_rule(position: Option<usize>, text: &str, result: MessageFinish) -> bool {
        match result {
            MessageFinish::Close(index) => position == Some(index),
            MessageFinish::Standalone { delta } => position is None && delta == (text@.len() > 0),
        }
    }

    pub open spec fn conversation_item_rule(row: ConversationRow, turn: u64, index: usize, result: ConversationItem) -> bool {
        match result {
            ConversationItem::Reset(sequence) => row == ConversationRow::Turn(sequence),
            ConversationItem::User => row is Owner,
            ConversationItem::Assistant { turn: sequence, index: ordinal } => row is Agent && sequence == turn && ordinal == index,
            ConversationItem::Skip => row is Other,
        }
    }

    pub open spec fn projection_origin_rule<'a,T>(
        agent: &str, observed: &str, response: Option<&'a T>, admitted: Option<u64>, result: Option<(&'a T,u64)>,
    ) -> bool {
        match result {
            Some((id, date)) => agent@ == observed@ && response == Some(id) && admitted == Some(date),
            None => agent@ != observed@ || response is None || admitted is None,
        }
    }

    pub open spec fn projection_turn_rule(turn: u64, sequence: u64, declared: Option<u64>, result: bool) -> bool {
        result == (declared == Some(sequence) && turn == sequence)
    }

    pub open spec fn turn_sum(a: u64, b: u64) -> int {
        if a as int + b as int > u64::MAX as int { u64::MAX as int } else { a as int + b as int }
    }

    pub open spec fn turn_effect_rule(turn: u64, active: bool, lost: u64, evidence: TurnEvidence, result: TurnEffect) -> bool {
        match result {
            TurnEffect::Stop => evidence is Started,
            TurnEffect::Remember => match evidence {
                TurnEvidence::PreWrite(seq) => seq as int + 1 == turn,
                _ => false,
            },
            TurnEffect::Usage { input, output, total } => total == turn_sum(input, output)
                && (evidence == TurnEvidence::Usage(input, output) || evidence == TurnEvidence::Updated(Some(turn), input, output)),
            TurnEffect::Gap(count) => active && match evidence {
                TurnEvidence::Gap(frames) => count == turn_sum(lost, frames),
                _ => false,
            },
            TurnEffect::Completed => evidence == TurnEvidence::Completed(turn),
            TurnEffect::Failed => evidence == TurnEvidence::Failed(turn),
            TurnEffect::Interrupted => evidence == TurnEvidence::Interrupted(turn),
            TurnEffect::Ignore => match evidence {
                TurnEvidence::Started | TurnEvidence::Usage(_, _) => false,
                TurnEvidence::PreWrite(seq) => seq as int + 1 != turn,
                TurnEvidence::Updated(observed, _, _) => observed != Some(turn),
                TurnEvidence::Gap(_) => !active,
                TurnEvidence::Completed(seq) | TurnEvidence::Failed(seq) | TurnEvidence::Interrupted(seq) => seq != turn,
                TurnEvidence::Other => true,
            },
        }
    }

    pub open spec fn turn_loss_rule(active: bool, lost: u64, result: Option<u64>) -> bool {
        match result {
            Some(count) => !active && count == lost && count > 0,
            None => active || lost == 0,
        }
    }

    pub open spec fn deferred_projection_rule(expected: Option<&str>, terminal: bool, observed: DeferredEvidence<'_>, result: bool) -> bool {
        let original = match (expected, observed.detail) {
            (Some(left), Some(right)) => left@ == right@,
            _ => false,
        };
        let prior = match observed.prewrite {
            Some((seq, at)) => observed.sequence as int == seq as int + 1 && observed.at@ == at@,
            None => false,
        };
        result == (original && prior && !terminal && observed.class@ == "input_authority_unavailable_before_write"@)
    }

    pub open spec fn projected_status_rule(status: RecordedStatus, result: IndexedStatus) -> bool {
        match result {
            IndexedStatus::Queued => status is Queued,
            IndexedStatus::InProgress => status is InProgress || status is WaitingAction,
            IndexedStatus::Completed => status is Completed,
            IndexedStatus::Failed => status is Failed,
            IndexedStatus::Incomplete => status is Cancelled,
        }
    }

    pub open spec fn projected_terminal_rule(status: IndexedStatus, result: bool) -> bool {
        result == !(status is Queued || status is InProgress)
    }

    pub open spec fn projected_failure_rule(code: ProjectedFailure, result: &'static str) -> bool {
        (code is OwnerBudgetExhausted ==> result@ == "owner_budget_exhausted"@)
            && (code is TurnBudgetExhausted ==> result@ == "turn_budget_exhausted"@)
            && (code is BudgetUnavailable ==> result@ == "budget_unavailable"@)
            && (code is PlatformBudgetExhausted ==> result@ == "platform_budget_exhausted"@)
            && (code is SessionCapacityUnavailable ==> result@ == "session_capacity_unavailable"@)
            && (code is QueueTimeout ==> result@ == "agent_command_queue_timeout"@)
            && (code is SandboxReviveTimeout ==> result@ == "sandbox_revive_timeout"@)
            && (code is AuthorityRevoked ==> result@ == "agent_command_authority_revoked"@)
            && (code is AuthorityUnavailable ==> result@ == "agent_command_authority_unavailable"@)
            && (code is AgentUnavailable ==> result@ == "agent_unavailable"@)
            && (code is TargetTurnChanged ==> result@ == "target_turn_changed"@)
            && (code is RuntimeUnavailable ==> result@ == "runtime_unavailable"@)
            && (code is RuntimeLost ==> result@ == "runtime_lost"@)
            && (code is CredentialSetupRequired || code is ConnectionsRequired || code is ExecutionFailed
                ==> result@ == "agent_command_execution_failed"@)
    }

    pub open spec fn projected_guidance_rule(code: ProjectedFailure, capacity: &'static str, budget: Option<&'static str>, result: &'static str) -> bool {
        (code is SessionCapacityUnavailable ==> result@ == capacity@)
            && (!(code is SessionCapacityUnavailable) && budget is Some ==> result@ == budget->Some_0@)
            && (!(code is SessionCapacityUnavailable) && budget is None ==> result@ == "The admitted Agent command could not complete."@)
    }

    pub open spec fn control_problem_rule<B,F>(failure: ControlFailure<B,F>, result: ControlProblem) -> bool {
        match failure {
            ControlFailure::ExternalApproval => result is ExternalApproval,
            ControlFailure::Busy => result is Busy,
            ControlFailure::Command(fault) => match result {
                ControlProblem::Forward => queued_problem_rule(fault, QueuedProblem::Forward),
                ControlProblem::Invalid => queued_problem_rule(fault, QueuedProblem::Invalid),
                ControlProblem::Conflict => queued_problem_rule(fault, QueuedProblem::Conflict),
                _ => false,
            },
        }
    }

    pub open spec fn cancel_conceal_rule(status: u16, result: bool) -> bool {
        result == (403 <= status && status <= 403)
    }

    pub open spec fn capabilities_access_rule<T>(caller: Option<&T>, result: bool) -> bool {
        result == !(caller is None)
    }

    pub open spec fn control_status_rule(failure: ProjectedFailure, result: ControlStatus) -> bool {
        match result {
            ControlStatus::QueueTimeout => failure is QueueTimeout,
            ControlStatus::AuthorityRevoked => failure is AuthorityRevoked,
            ControlStatus::AuthorityUnavailable => failure is AuthorityUnavailable,
            ControlStatus::CredentialSetupRequired => failure is CredentialSetupRequired,
            ControlStatus::ConnectionsRequired => failure is ConnectionsRequired,
            ControlStatus::AgentUnavailable => failure is AgentUnavailable,
            ControlStatus::TargetTurnChanged => failure is TargetTurnChanged,
            ControlStatus::RuntimeUnavailable => failure is RuntimeUnavailable || failure is SandboxReviveTimeout,
            ControlStatus::RuntimeLost => failure is RuntimeLost,
            ControlStatus::ExecutionFailed => failure is ExecutionFailed || failure is OwnerBudgetExhausted
                || failure is TurnBudgetExhausted || failure is BudgetUnavailable
                || failure is PlatformBudgetExhausted || failure is SessionCapacityUnavailable,
        }
    }

    pub open spec fn targeted_reply_rule<T>(value: TargetedFailure<T>, result: TargetedReply<T>) -> bool {
        match result {
                TargetedReply::Admission(error) => value == TargetedFailure::Admission(error),
                TargetedReply::NotAdmitted => value is Stale,
                TargetedReply::Unsupported => value is Capability,
            }
    }

    pub open spec fn run_props_rule(props: Option<&[&str]>, result: bool) -> bool {
        match props {
            None => !result,
            Some(keys) => result == (keys@.len() == 0 || (keys@.len() == 1 && keys@[0]@ == "answerContext"@)),
        }
    }

    pub open spec fn run_user_rule(roles: Seq<&str>, result: Option<usize>) -> bool {
        let first_excluded = if result is Some { result->Some_0 as int + 1 } else { 0int };
        (result is Some ==> result->Some_0 < roles.len() && roles[result->Some_0 as int]@ == "user"@)
            && forall|j: int| first_excluded <= j < roles.len() ==> #[trigger] roles[j]@ != "user"@
    }

    pub open spec fn run_input_rule<'a>(id: Option<&str>, answers: usize, prompt: Option<&'a str>, result: RunInput<'a>) -> bool {
        let valid_id = id is None || (id->Some_0.spec_bytes().len() <= 128 && nonblank_response_text(id->Some_0));
        let valid = valid_id && answers <= 1;
        match result {
            RunInput::Invalid => !valid,
            RunInput::Missing => valid && answers == 0 && response_nonblank_rule(prompt, None),
            RunInput::Message(text) => valid && answers == 0 && response_nonblank_rule(prompt, Some(text)),
            RunInput::Approval => valid && answers == 1,
        }
    }

    pub open spec fn run_approval_rule(status: Option<&str>, decision: Option<&str>, result: RunApproval) -> bool {
        let resolved = status is Some && status->Some_0@ == "resolved"@ && decision is Some;
        let allow = resolved && decision->Some_0@ == "allow"@;
        let abort = resolved && decision->Some_0@ == "abort"@;
        match result {
            RunApproval::Allow => allow,
            RunApproval::Abort => abort,
            RunApproval::Deny => !allow && !abort,
        }
    }

    pub open spec fn run_watch_rule(command: RunCommand, result: RunWatch) -> bool {
        match result {
            RunWatch::Message => command is Message,
            RunWatch::AuthorizedApproval => command is Approval,
            RunWatch::Control => command is Other,
        }
    }

    pub open spec fn run_cursor_rule(command: RunCommand, turn: u64, operation: u64, result: u64) -> bool {
        (command is Message && turn == 0 ==> result == 0)
            && (command is Message && turn > 0 ==> result as int + 1 == turn)
            && (!(command is Message) ==> result == operation)
    }

    pub open spec fn run_receipt_rule(command: RunCommand, result: bool) -> bool {
        result == !(command is Approval || command is Other)
    }

    pub open spec fn run_receipt_key_rule<T>(header: Option<&T>, result: bool) -> bool {
        result == !(header is None)
    }

    pub open spec fn run_authority_lost_rule(fault: RunReadFailure, result: bool) -> bool {
        result == (fault is Forbidden || fault is Missing || fault is Access
            || fault is StoreMissing || fault is StoreConflict || fault is MembershipMissing || fault is InvalidEvidence)
    }

    pub open spec fn agui_tool_start_rule(status: &str, result: bool) -> bool {
        result == (status@ == "failed"@ || status@ == "completed"@)
    }

    pub open spec fn agui_title_rule(source: &str, result: &'static str) -> bool {
        (source@ == "owner_override"@ ==> result@ == "/ownerTitle"@)
            && (source@ != "owner_override"@ ==> result@ == "/title"@)
    }

    pub open spec fn agui_ending_rule(kind: AguiEnding, result: bool) -> bool {
        result == (kind is Completed || kind is Failed || kind is Interrupted || kind is Approval
            || kind is Stopped || kind is Deleted)
    }

    pub open spec fn agui_live_kind_rule(kind: AguiLiveKind, result: &'static str) -> bool {
        (kind is Message ==> result@ == "TEXT_MESSAGE_CONTENT"@)
            && (kind is Thought ==> result@ == "REASONING_MESSAGE_CONTENT"@)
    }

    pub open spec fn agui_frame_position_rule(count: usize, sequence: u64, result: Option<(usize,u64)>) -> bool {
        match result {
            None => count == 0,
            Some((index, id)) => index as int + 1 == count && id == sequence,
        }
    }

    pub open spec fn agui_features_rule(live: bool, result: (bool, bool)) -> bool {
        result.0 == live && result.1 == live
    }

    pub open spec fn legacy_read_rule<T>(
        stream: Option<bool>, starting_after: Option<u64>, include: Option<&str>,
        id: Option<T>, paged: Option<bool>, after: Option<u64>, result: LegacyRead<T>,
    ) -> bool {
        let supported = stream is None && starting_after is None && include is None;
        match result {
            LegacyRead::Query => !supported,
            LegacyRead::Missing => supported && id is None,
            LegacyRead::Cursor => supported && id is Some && paged != Some(true) && after is Some,
            LegacyRead::Full(value) => supported && id == Some(value) && paged != Some(true) && after is None,
            LegacyRead::Page(value, start) => supported && id == Some(value) && paged == Some(true)
                && (after is None ==> start == 0) && (after is Some ==> after == Some(start)),
        }
    }

    pub open spec fn legacy_caller_rule(
        subject: &str, capabilities: Seq<u8>, observed: &str, grants: Seq<u8>, result: bool,
    ) -> bool {
        result == (subject@ == observed@ && capabilities =~= grants)
    }

    pub open spec fn legacy_source_rule(agent: &str, turn: u64, seen: &str, declared: Option<u64>, result: bool) -> bool {
        result == (agent@ == seen@ && declared == Some(turn))
    }

    pub open spec fn legacy_message_page_rule(from: u64, messages: u64, limit: u16, result: Option<u64>) -> bool {
        match result {
            None => from > messages || !(1 <= limit <= 8),
            Some(end) => 1 <= limit <= 8 && from <= messages && end <= messages && from <= end
                && end as int <= from as int + 1 && (end == messages || end as int == from as int + 1),
        }
    }

    pub open spec fn legacy_suffix_rule(index: usize, result: Option<usize>) -> bool {
        match result {
            None => index == 0,
            Some(suffix) => suffix == index && suffix > 0,
        }
    }

    pub open spec fn legacy_turn_visible_rule(next: Option<usize>, active: bool, result: bool) -> bool {
        !result == (next is Some && active)
    }

    pub open spec fn legacy_rank(key: &str) -> u8 {
        if key@ == "instructions"@ { 0 }
        else if key@ == "reasoning"@ { 1 }
        else if key@ == "tools"@ { 2 }
        else if key@ == "tool_choice"@ { 3 }
        else if key@ == "background"@ { 4 }
        else if key@ == "stream_options"@ { 5 }
        else if key@ == "starting_after"@ { 6 }
        else if key@ == "include"@ { 7 }
        else if key@ == "conversation"@ || key@ == "input"@ || key@ == "stream"@
            || key@ == "metadata"@ || key@ == "previous_response_id"@ || key@ == "model"@ || key@ == "store"@ { 9 }
        else { 8 }
    }

    pub open spec fn legacy_priority_rule(key: &str, result: u8) -> bool {
        result == legacy_rank(key)
    }

    pub open spec fn legacy_field_rule(keys: Seq<&str>, result: Option<(usize,u8)>) -> bool {
        match result {
            None => forall|i: int| 0 <= i < keys.len() ==> #[trigger] legacy_rank(keys[i]) == 9,
            Some((i, rank)) => i < keys.len() && rank < 9 && legacy_rank(keys[i as int]) == rank
                && (forall|j: int| 0 <= j < keys.len() ==> rank <= #[trigger] legacy_rank(keys[j]))
                && (forall|j: int| 0 <= j < i ==> rank < #[trigger] legacy_rank(keys[j])),
        }
    }

    pub open spec fn legacy_previous_rule(conversation: &str, supplied: Option<Option<(&str,u64)>>, result: Result<Option<u64>, ()>) -> bool {
        let valid = supplied is Some && supplied->Some_0 is Some && supplied->Some_0->Some_0.0@ == conversation@;
        match result {
            Ok(None) => supplied is None,
            Ok(Some(turn)) => valid && supplied->Some_0->Some_0.1 == turn,
            Err(()) => supplied is Some && !valid,
        }
    }

    pub open spec fn legacy_override_rule(key: &str, id: &str, result: bool) -> bool {
        let resource = key@ == "agent_profile"@ || key@ == "workspace"@ || key@ == "sandbox"@;
        let valid = forall|i: int| 0 <= i < id@.len() ==> 32 <= (#[trigger] id@[i] as u32)
            && !(127 <= id@[i] as u32 <= 159);
        result == (resource && id.spec_bytes().len() <= 128 && nonblank_response_text(id) && valid)
    }

    pub open spec fn legacy_tool_rule(row: LegacyToolRow, slot: Option<&usize>, result: LegacyToolAction) -> bool {
        match result {
            LegacyToolAction::Patch(index) => slot is Some && index == *slot->Some_0,
            LegacyToolAction::Create => slot is None && row is Update,
            LegacyToolAction::Ignore => slot is None && row is Report,
        }
    }

    pub open spec fn legacy_annotations_rule(role: &str, result: bool) -> bool {
        result == (role@ == "assistant"@)
    }

    pub open spec fn legacy_options_rule(
        stream: Option<Option<bool>>, model: Option<Option<&str>>, store: Option<Option<bool>>,
        result: Result<(), ResponseOptionRefusal>,
    ) -> bool {
        let streaming = stream == Some(Some(true));
        let valid_model = model != Some(None);
        let durable = store is None || store == Some(Some(true));
        match result {
            Err(ResponseOptionRefusal::Stream) => !streaming,
            Err(ResponseOptionRefusal::Model) => streaming && !valid_model,
            Err(ResponseOptionRefusal::Store) => streaming && valid_model && !durable,
            Ok(()) => streaming && valid_model && durable,
        }
    }

    pub open spec fn legacy_message_text(message: DecodedInputMessage<'_>) -> Option<&str> {
        if !user_message_rule(message.role, message.kind, message.fields != if message.kind is Some { 3usize } else { 2usize }) {
            None
        } else {
            match message.content {
                DecodedMessageText::Text(text) => Some(text),
                DecodedMessageText::Parts(parts) if parts@.len() == 1 => input_part_text(parts@[0]),
                _ => None,
            }
        }
    }

    pub open spec fn legacy_input_rule(decoded: DecodedResponseInput<'_>, result: Option<&str>) -> bool {
        let text = match decoded {
            DecodedResponseInput::Text(text) => Some(text),
            DecodedResponseInput::Messages { count: 1, first: Some(message) } => legacy_message_text(message),
            _ => None,
        };
        match text {
            Some(text) if text@.len() > 0 => result == Some(text),
            _ => result is None,
        }
    }

    pub open spec fn legacy_feed_rule(count: usize, pagination: bool, ended: bool, result: LegacyFeed) -> bool {
        match result {
            LegacyFeed::Deliver => count > 0,
            LegacyFeed::Pagination => count == 0 && pagination,
            LegacyFeed::Close => count == 0 && !pagination && ended,
            LegacyFeed::Poll => count == 0 && !pagination && !ended,
        }
    }

    pub open spec fn legacy_stream_row_rule(
        turn: u64, cursor: u64, seq: u64, start: Option<u64>, message: bool, result: LegacyStreamRow,
    ) -> bool {
        let later = start is Some && start != Some(turn);
        let visible = seq >= turn && !later;
        match result {
            LegacyStreamRow::Ignore => seq < turn || (visible && seq <= cursor && !message),
            LegacyStreamRow::Stop => seq >= turn && later,
            LegacyStreamRow::Count => visible && seq <= cursor && message,
            LegacyStreamRow::Deliver => visible && seq > cursor && !message,
            LegacyStreamRow::Message => visible && seq > cursor && message,
        }
    }

    pub open spec fn legacy_fragment_rule(header: LiveHeader<'_>, turn: u64, source: LiveSource<'_>, result: AguiFragment) -> bool {
        let scoped = header.agent@ == source.agent@ && header.generation == Some(source.generation)
            && header.turn == Some(turn) && turn == source.turn;
        let admitted = source.kind is Thought || source.after >= header.committed;
        match result {
            AguiFragment::Ignore => !scoped || (source.after <= header.head && !admitted),
            AguiFragment::Hold => scoped && source.after > header.head,
            AguiFragment::Publish => scoped && source.after <= header.head && admitted,
        }
    }

    pub open spec fn legacy_chunk_rule(bytes: Seq<u8>, used: usize, limit: usize, result: usize) -> bool {
        let budget = if used > limit { 0int } else { limit as int - used as int };
        result <= bytes.len() && result <= budget && (result == 0 || text_boundary(bytes, result as int))
            && forall|j: int| result < j <= bytes.len() && j <= budget ==> !text_boundary(bytes, j)
    }

    pub open spec fn legacy_live_slot_rule(announced: bool, ordinal: usize, count: usize, live: usize, next: usize, result: (bool, usize)) -> bool {
        result.0 == (announced && ordinal == count)
            && (result.0 ==> result.1 == live) && (!result.0 ==> result.1 == next)
    }

    pub open spec fn legacy_delta_rule(text: Seq<u8>, prior: Seq<u8>, result: Option<usize>) -> bool {
        let extends = prior.len() < text.len() && (forall|j: int| 0 <= j < prior.len() ==> #[trigger] prior[j] == text[j]);
        match result {
            None => !extends,
            Some(offset) => extends && offset == prior.len(),
        }
    }

    pub open spec fn legacy_opening_rule(announced: bool, result: Option<(&'static str, &'static str)>) -> bool {
        match result {
            None => announced,
            Some((created, progress)) => !announced && created@ == "response.created"@ && progress@ == "response.in_progress"@,
        }
    }

    pub open spec fn legacy_next_rule(
        indexed: bool, tools: Option<usize>, frames: Option<usize>,
        pagination: bool, more: bool, status: IndexedStatus, result: LegacyNext,
    ) -> bool {
        let fits = !indexed || (tools is Some && tools->Some_0 <= 4194304
            && frames is Some && frames->Some_0 <= 25165824);
        let release = fits && !pagination;
        let final_status = status is Completed || status is Failed || status is Incomplete;
        match result {
            LegacyNext::Overflow => !fits,
            LegacyNext::PendingError => fits && pagination,
            LegacyNext::Continue => release && more,
            LegacyNext::Terminal => release && !more && final_status,
            LegacyNext::Live => release && !more && !final_status,
        }
    }

    pub open spec fn legacy_poll_rule(indexed: bool, pending: usize, more: bool, quiet: usize, result: LegacyPoll) -> bool {
        match result {
            LegacyPoll::Immediate => pending > 0 || (more && !indexed),
            LegacyPoll::Pause => !more && pending == 0,
            LegacyPoll::Yield => pending == 0 && indexed && more && quiet == 7,
            LegacyPoll::Continue(count) => pending == 0 && indexed && more && quiet != 7
                && (quiet < usize::MAX ==> count as int == quiet as int + 1)
                && (quiet == usize::MAX ==> count == usize::MAX),
        }
    }

    pub open spec fn legacy_page_cursor_rule(before: u64, observed: u64, visible: usize, result: u64) -> bool {
        (visible == 0 ==> result == observed) && (visible > 0 ==> result == before)
    }
}
