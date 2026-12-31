use cma_api_conversation::{
    LegacyFeed, legacy_feed, LegacyStreamRow, legacy_stream_row, legacy_fragment, legacy_chunk,
    legacy_live_slot, legacy_delta, legacy_opening, LegacyNext, legacy_next, LegacyPoll,
    legacy_poll, legacy_page_cursor,
};
use cma_api_conversation::{
    legacy_priority, legacy_field, legacy_previous, legacy_override, LegacyToolRow,
    LegacyToolAction, legacy_tool, legacy_annotations, legacy_options, legacy_input,
};
use cma_api_conversation::{
    LegacyRead, legacy_read, legacy_caller, legacy_source, legacy_message_page, legacy_suffix,
    legacy_turn_visible,
};
use cma_api_conversation::{
    run_props, run_user, RunInput, run_input, RunApproval, run_approval, RunCommand, RunWatch,
    run_watch, run_cursor, run_receipt, run_receipt_key, RunReadFailure, run_authority_lost,
    agui_tool_start, agui_title, AguiEnding, agui_ending, AguiLiveKind, agui_live_kind,
    agui_frame_position, agui_features,
};
use cma_api_conversation::{
    ControlFailure, ControlProblem, control_problem, cancel_conceal, capabilities_access,
    ControlStatus, control_status, TargetedFailure, TargetedReply, targeted_reply,
};
use cma_api_conversation::{
    OutputDelta, output_delta, tool_open, ToolClosure, tool_closure, MessageFinish,
    message_finish, ConversationRow, ConversationItem, conversation_item, projection_origin,
    projection_turn, TurnEvidence, TurnEffect, turn_effect, turn_loss, DeferredEvidence,
    deferred_projection, RecordedStatus, projected_status, projected_terminal, ProjectedFailure,
    projected_failure, projected_guidance,
};
use cma_api_conversation::{
        IndexedRead, IndexedWindow, indexed_window, IndexedCharge, indexed_charge, indexed_more,
    indexed_seek, indexed_midpoint, indexed_probe, indexed_messages, HiddenRow, hidden_row,
    indexed_message, message_seek, change_seek, ChangeRead, change_read, indexed_advance,
    indexed_bytes, IndexedTool, indexed_tool_changed, indexed_tool_start, indexed_tool_cut,
    indexed_events, indexed_frame_number, indexed_final_item, visible_ordinal, indexed_unique,
    IndexedMetadata, indexed_metadata, indexed_delta, indexed_start, indexed_terminal,
    IndexedStatus, indexed_kind,
};
use cma_api_conversation::{
    command_evidence, command_problem, context_reason, context_setup, context_status,
    funding_response, queue_response, queued_problem, CommandEvidence, CommandFault,
    CommandProblem, ContextSetup, FundingFault, FundingResponse, QueueFault, QueueOperation,
    QueueResponse, QueuedProblem,
};
use cma_api_conversation::{
    indexed_offset, legacy_offset, page_action, page_bounded, page_reaches, page_refusal,
    retained_cursor, IndexedOffset, PageAction, PageFault, PageState,
};
use cma_api_conversation::{
    diagnostic_cursor, diagnostic_delivery, diagnostic_method, diagnostic_site, DiagnosticDelivery,
    diagnostic_fields, DiagnosticSource,
};
use cma_api_conversation::{page_retry, PageRetry, PageRetryHint};
use cma_api_conversation::{
    legacy_output, output_budget, output_cursor, retained_id, retained_page, response_query,
    retrieve_query, seen_metadata, seen_reading, OutputCursor, OutputSpan, ResponseQuery,
    SeenCommand, SeenHeader,
};
use cma_api_conversation::{
    agent_http, agent_problem, agent_read_refusal, cursor_refusal, denied_frame, terminal_trace,
    AgentReadFault, AgentRefusal, DeniedFrame,
};
use cma_api_conversation::{
    binding_refresh, binding_release, legacy_start, observation_failure, observation_notice,
    receipt_read, replay_fallback, replay_format, replay_opening, response_frame_id,
    response_page_entry, response_page_seen, BindingRelease, ObservationNotice, ReceiptRead,
    ReplayOpening, ResponseDispatch, ResponseFrameId, ResponsePageEntry, ResponseReceipt,
};
use cma_api_conversation::{sender_observation, sender_prefix, sender_route};
use cma_api_conversation::{
    read_action, read_advanced, read_category_name, read_custody, read_disclosure, read_recovery,
    read_review, read_stream_code, source_observation, ReadAction, ReadDisclosure, ReadFault,
    ResponseReadFailure,
};
use cma_api_conversation::{
    minimal_receipt, submission_alias, submission_body, submission_envelope, submission_failure,
    submission_key, submission_path, submission_revision, MinimalReceiptFailure, SubmissionFailure,
    SubmissionPath, SubmissionProblem, SubmissionRefusal,
};
use cma_api_conversation::{
    input_receipt, interruption_result, interruption_text, receipt_after, receipt_budget,
    receipt_command, receipt_completion, receipt_key, receipt_observation, receipt_path,
    receipt_refusal, response_read_policy, review_limit, InputReceipt, InterruptionFailure,
    InterruptionResult, ReadPolicy, ReceiptDeadlineChoice, ReceiptError, ReceiptObservation,
    ReceiptPath, ReceiptRefusal,
};
use cma_api_conversation::{
    control_body, control_coordinates, control_header, control_key, control_origin, control_read,
    queued_cursor, queued_distinct, queued_eligibility, queued_limit, queued_row, send_now_preference,
    ControlBodyKind, ControlCommand, ControlCoordinates, ControlRead,
};
use cma_api_conversation::BindingSource;
use cma_api_conversation::{
    binding_admission, binding_context_read, binding_response, context_event, provider_refusal,
    retained_conflict, setup_decision, BindingAdmission, BindingAdmissionFailure, BindingContextRead,
    BindingFailure, BindingResponse, ProviderRefusal, RetainedConflict, RetainedRead,
    SetupDecision, SetupFailure,
};
use cma_api_conversation::{
    approval_active_turn, approval_binding, approval_character, approval_header, approval_identity,
    approval_inbox, approval_next, approval_payload, approval_read_path, approval_retained,
    approval_turn, approval_url, approval_visibility, ApprovalBinding, ApprovalHeader, ApprovalOrigin,
    ApprovalOutput, ApprovalPayload, ApprovalReader, ApprovalTurnRead, ApprovalVisibility,
};
use cma_api_conversation::{companion_paused, CompanionSandboxStatus, launch_head, launch_header, launch_options, launch_poll, launch_problem, launch_standing, LaunchPoll, LaunchProblem, LaunchStanding};
use cma_api_conversation::{AguiEnd, AguiInitialRead, AguiRefresh, AguiRelease, AguiResume, AguiValidation, agui_cache, agui_incarnation, agui_initial_read, agui_missing, agui_page_scope, agui_refresh, agui_release, agui_resume_turn, agui_submit, agui_terminal, agui_turn_start, agui_validation, agui_waiting};
use cma_api_conversation::{DiscoveryStep, discovery_step, current_run, ReplayQueueStep, replay_queue_step, AguiFragment, agui_fragment, AguiRow, agui_row, TextStep, text_step, AguiOpening, agui_opening, agui_header, AguiFailure, AguiRefusal, agui_refusal, agui_source, agui_close, agui_budget, agui_drain, agui_interrupt, agui_live, AguiTextRole, agui_text_role, AguiPath, agui_path, AguiGrant, agui_grant, agui_follow, agui_turn};
use cma_api_conversation::{
    LiveDisposition, LiveHeader, LiveSource, LiveKind, StreamOwner, StreamHead, ReattachFacts, ReattachStep,
    LiveInterruption, live_disposition, current_live, deferred_live, stream_owner_matches, stream_head_matches,
    reattach_step, live_interruption, capture_drained_owner, live_tail_ready, wait_for_live, refresh_tail_required,
    stream_opening, stream_read_bound, stream_ended, stream_payload_fits, live_batch_validation, release_authorized,
};
use cma_api_conversation::{item_position, items_field, items_query, items_page, ItemsCursor, ItemsPage, ItemsQuery, ItemsQueryError, MissingItemCursor};
use cma_api_conversation::{
    agent_tail_read, binding_resolution, binding_service, deferred_fragment, input_text_kind,
    replay_frame, replay_read_before_deadline, replay_retry, replay_timeout, response_page_cursor,
    responses_input_text, user_message_input,
    AgentTailRead, BindingCaller, BindingResolution, BindingServiceUnavailable, DeferredFragment,
    DeferredFragmentFacts, ReplayFrame, ReplayRetryBudget, ReplayTimeout, StoredBindingOwner,
};
use cma_api_conversation::{
    agui_query_position, agui_reconnect_position, coordinate_dot, coordinate_separator,
    cursor_fields, cursor_shape_matches, cursor_wire_valid, decide_fragment_release, equal_cursor_bytes,
    agent_follow_default, agent_snapshot_default, agent_ui_transport, agent_wake_floor,
    decoded_query_field_valid, event_context_versions_match, event_cursor, event_query_fits,
    external_approval_projection, fragment_release_check, frame_release_check,
    historical_model_for_turn, historical_model_name, historical_model_step, first_model_turn,
    indexed_final_text, indexed_text_delta_matches,
    indexed_text_source, indexed_tool_position_matches, initial_paged_replay, launch_cursor_source,
    launch_id_fits, launch_page_limit, launch_page_matches, launch_step, legacy_model_known,
    matches_binding_principal, model_turn_matches,
    page_cursor, parse_event_coordinates, parse_page_coordinates, parse_replay_boolean,
    percent_triplet_at, require_event_context_key, response_metadata_count_fits,
    response_metadata_pair_fits, response_options, responses_replay_cursor, snapshot_limit,
    tail_query, valid_incarnation, well_formed_percent_encoding, ApprovalEvent, ApprovalProjection,
    CursorRefusal, EventContextCaller, EventContextKeyRefusal, FinalText, FragmentCheck,
    FragmentRelease, IndexedTextSource, ModelRow, ModelStep, ReleaseCheck, ReplayHeader,
    ReplayRefusal, ResponseOptionRefusal, TailHeader, TailRefusal,
};
use cma_api_conversation::{decimal_value, decoded_decimal_bytes, parse_decimal, parse_decimal_bytes, response_id_fields};
use cma_api_conversation::{
    previous_response, response_conversation, response_creation_field_allowed,
    response_message_count_fits, response_model, response_predecessor, response_true_flag,
    InvalidResponseModel, InvalidResponsePredecessor, PreviousResponseRefusal,
    ResponseConversationRefusal,
};
use cma_api_conversation::{indexed_event_count, IndexedReplayCounts};
use cma_api_conversation::{
    conversation_id, first_unsupported_response_field, response_metadata_fits, response_nonblank,
    response_text_parts, DecodedConversation, DecodedInputMessage, DecodedInputPart,
    DecodedMessageText, DecodedResponseInput, DecodedResponseOptions, response_create_plan,
    ResponseCreateRefusal,
};
use std::cmp::Ordering;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {
    pub fn check_indexed_event_count(counts: &IndexedReplayCounts, includes_tools: bool) {
        let above = IndexedReplayCounts {
            messages: 0,
            nonempty_messages: 0,
            text_deltas: 9_007_199_254_740_992u64,
            finished_deltas: 0,
            open_text_bytes: 0,
            tool_starts: u64::MAX,
            tool_finishes: u64::MAX,
        };
        let refused = indexed_event_count(&above, false);
        assert(refused.is_none()); // checks indexed_event_count_rule with check_indexed_event_count in text_and_tool_frames_keep_their_ids_and_order_across_every_indexed_resume
        let at_ceiling = IndexedReplayCounts { text_deltas: 9_007_199_254_740_991u64, ..above };
        let accepted = indexed_event_count(&at_ceiling, false);
        assert(accepted == Some(9_007_199_254_740_991u64));
        let tool_overflow = indexed_event_count(&at_ceiling, true);
        assert(tool_overflow.is_none());

        let mixed = IndexedReplayCounts {
            messages: 3,
            nonempty_messages: 2,
            text_deltas: 7,
            finished_deltas: 1,
            open_text_bytes: 8,
            tool_starts: 4,
            tool_finishes: 3,
        };
        let visible = indexed_event_count(&mixed, true);
        assert(visible == Some(39));
        let hidden = indexed_event_count(&mixed, false);
        assert(hidden == Some(25));

        let overflowing_prefix = IndexedReplayCounts {
            nonempty_messages: 1,
            text_deltas: u64::MAX,
            finished_deltas: u64::MAX,
            ..above
        };
        let overflow = indexed_event_count(&overflowing_prefix, false);
        assert(overflow.is_none());
        let excessive_finished = IndexedReplayCounts { finished_deltas: 27, ..mixed };
        let underflow = indexed_event_count(&excessive_finished, true);
        assert(underflow.is_none());

        let result = indexed_event_count(counts, includes_tools);
        let ghost prefix = 5 * counts.messages as int + counts.nonempty_messages as int
            + counts.text_deltas as int + if counts.open_text_bytes != 0 { 2int } else { 0int };
        if let Some(frames) = result {
            assert(frames <= 9_007_199_254_740_991u64);
            assert(prefix <= u64::MAX as int && counts.finished_deltas as int <= prefix);
            if includes_tools {
                assert(frames as int + counts.finished_deltas as int
                    == prefix + 2 * counts.tool_starts as int + 2 * counts.tool_finishes as int);
            } else {
                assert(frames as int + counts.finished_deltas as int == prefix);
            }
        } else if !includes_tools {
            assert(prefix > u64::MAX as int || counts.finished_deltas as int > prefix
                || prefix > counts.finished_deltas as int + 9_007_199_254_740_991int);
        }
    }

    pub fn check_previous_response(non_null: bool, body: bool, path: bool) {
        let alias = previous_response(true, false, true);
        assert(alias == Err(PreviousResponseRefusal::ConversationConflict)); // checks previous_response_rule with check_previous_response in responses_v2_previous_response_and_conversation_keep_typed_refusal_order
        let unsupported = previous_response(true, false, false);
        assert(unsupported == Err(PreviousResponseRefusal::Unsupported));
        let absent = previous_response(false, true, true);
        assert(absent.is_ok());

        let result = previous_response(non_null, body, path);
        assert(result.is_ok() == !non_null);
        if non_null && (body || path) {
            assert(result == Err(PreviousResponseRefusal::ConversationConflict));
        }
    }

    pub fn check_response_conversation(body: Option<Option<&str>>, path: Option<&str>) {
        proof! {
            reveal_strlit("agt_one");
            reveal_strlit("agt_two");
        }
        let conflict = response_conversation(Some(Some("agt_one")), Some("agt_two"));
        assert(conflict == Err(ResponseConversationRefusal::AliasMismatch)); // checks response_conversation_rule with check_response_conversation in responses_v2_previous_response_and_conversation_keep_typed_refusal_order
        let omitted = response_conversation(None, Some("agt_one"));
        assert(omitted == Ok("agt_one"));
        let invalid = response_conversation(Some(None), Some("agt_one"));
        assert(invalid == Err(ResponseConversationRefusal::Invalid));
        let missing = response_conversation(None, None);
        assert(missing == Err(ResponseConversationRefusal::Required));

        let selected = response_conversation(body, path);
        if let Ok(id) = selected {
            if let Some(path_id) = path {
                assert(id@ == path_id@);
            }
            if let Some(Some(requested)) = body {
                assert(id == requested);
            }
        }
        assert((selected == Err(ResponseConversationRefusal::Required)) == (body.is_none() && path.is_none()));
        assert((selected == Err(ResponseConversationRefusal::Invalid)) == (body == Some(None)));
    }

    pub fn check_response_predecessor(decoded: Option<Option<u64>>, has_answer_context: bool) {
        let too_large = response_predecessor(Some(Some(9_223_372_036_854_775_808u64)), false);
        assert(too_large == Err(InvalidResponsePredecessor)); // checks response_predecessor_rule with check_response_predecessor in responses_v2_predecessor_must_fit_a_positive_signed_turn_without_an_answer
        let last = response_predecessor(Some(Some(9_223_372_036_854_775_807u64)), false);
        assert(last == Ok(Some(9_223_372_036_854_775_807u64)));
        let mixed = response_predecessor(Some(Some(1)), true);
        assert(mixed == Err(InvalidResponsePredecessor));
        let append = response_predecessor(None, true);
        assert(append == Ok(None));

        let result = response_predecessor(decoded, has_answer_context);
        assert((result == Ok(None)) == decoded.is_none());
        if let Ok(Some(turn)) = result {
            assert(!has_answer_context && 0 < turn <= i64::MAX as u64);
            assert(decoded == Some(Some(turn)));
        }
    }

    pub fn check_response_message_count(count: usize) {
        let multiple = response_message_count_fits(2);
        assert(!multiple); // checks response_message_count_rule with check_response_message_count in responses_v2_checks_decoded_metadata_and_message_before_turn_order
        let single = response_message_count_fits(1);
        assert(single);
        let empty = response_message_count_fits(0);
        assert(!empty);

        let accepted = response_message_count_fits(count);
        assert(accepted == (count == 1));
    }

    pub fn check_response_creation_field(field: &str) {
        proof! {
            reveal_strlit("previous_response_ids");
            reveal_strlit("previous_response_id");
            reveal_strlit("conversation");
            reveal_strlit("input");
            reveal_strlit("stream");
            reveal_strlit("metadata");
            reveal_strlit("event_context");
            reveal_strlit("answer_context");
            reveal_strlit("after_turn_sequence");
            reveal_strlit("task_acceptance");
            reveal_strlit("model");
            reveal_strlit("store");
        }
        let unknown = response_creation_field_allowed("previous_response_ids");
        assert(!unknown); // checks response_creation_field_rule with check_response_creation_field in responses_v2_creation_shape_keeps_field_and_flag_refusals
        let conversation = response_creation_field_allowed("conversation");
        assert(conversation);

        let accepted = response_creation_field_allowed(field);
        if accepted {
            assert(field@.len() >= 5);
            assert(field@ != "previous_response_ids"@);
        }
    }

    pub fn check_response_flag(decoded: Option<Option<bool>>, required: bool) {
        let absent_stream = response_true_flag(None, true);
        assert(!absent_stream); // checks response_flag_rule with check_response_flag in responses_v2_creation_shape_keeps_field_and_flag_refusals
        let absent_store = response_true_flag(None, false);
        assert(absent_store);
        let false_store = response_true_flag(Some(Some(false)), false);
        assert(!false_store);
        let nonboolean = response_true_flag(Some(None), false);
        assert(!nonboolean);
        let true_stream = response_true_flag(Some(Some(true)), true);
        assert(true_stream);

        let accepted = response_true_flag(decoded, required);
        if let Some(value) = decoded {
            assert(accepted == (value == Some(true)));
        } else {
            assert(accepted == !required);
        }
    }

    pub fn check_response_model(decoded: Option<Option<u64>>) {
        let invalid = response_model::<u64>(Some(None));
        assert(invalid == Err(InvalidResponseModel)); // checks response_model_rule with check_response_model in responses_v2_creation_shape_keeps_field_and_flag_refusals
        let omitted = response_model::<u64>(None);
        assert(omitted == Ok(None));
        let named = response_model(Some(Some(5u64)));
        assert(named == Ok(Some(5)));

        let result = response_model(decoded);
        assert(result.is_err() == (decoded == Some(None)));
        if let Ok(Some(model)) = result {
            assert(decoded == Some(Some(model)));
        }
    }

    pub fn check_agent_tail_read(event_wake: bool, follow: bool, after: u64, head: u64, catch_up: bool) {
        let pending = agent_tail_read(true, true, 12, 12, true);
        assert(pending == AgentTailRead::Read); // checks agent_tail_read_rule with check_agent_tail_read in lagged_subscription_recovers_durably_then_reports_gap
        let behind = agent_tail_read(true, true, 11, 12, false);
        assert(behind == AgentTailRead::Read);
        let ahead = agent_tail_read(true, true, 13, 12, false);
        assert(ahead == AgentTailRead::Read);
        let live = agent_tail_read(true, true, 12, 12, false);
        assert(live == AgentTailRead::Observe);
        let fallback = agent_tail_read(false, true, 12, 12, false);
        assert(fallback == AgentTailRead::Poll);

        let action = agent_tail_read(event_wake, follow, after, head, catch_up);
        assert((action == AgentTailRead::Observe) == (event_wake && follow && after == head && !catch_up));
        assert((action == AgentTailRead::Read) == (after != head || catch_up));
    }

    pub fn check_deferred_fragment(facts: DeferredFragmentFacts) {
        let old = deferred_fragment(DeferredFragmentFacts {
            current_owner: false, same_agent: true, same_turn: true, same_generation: true,
            thought: false, after: 13, head: 13, committed: 13,
        });
        assert(old == DeferredFragment::Gap);
        let retired = deferred_fragment(DeferredFragmentFacts {
            current_owner: true, same_agent: true, same_turn: true, same_generation: false,
            thought: false, after: 14, head: 13, committed: 13,
        });
        assert(retired == DeferredFragment::CountLoss); // checks deferred_fragment_rule with check_deferred_fragment in runtime_race_gaps_stale_fragments_after_durable_catchup
        let ahead = deferred_fragment(DeferredFragmentFacts {
            current_owner: true, same_agent: true, same_turn: true, same_generation: true,
            thought: true, after: 14, head: 13, committed: 13,
        });
        assert(ahead == DeferredFragment::Drop);
        let current = deferred_fragment(DeferredFragmentFacts {
            current_owner: true, same_agent: true, same_turn: true, same_generation: true,
            thought: false, after: 13, head: 13, committed: 13,
        });
        assert(current == DeferredFragment::Keep);

        let ghost owned = facts.current_owner;
        let ghost same_stream = facts.same_agent && facts.same_turn && facts.same_generation;
        let ghost in_range = facts.after <= facts.head && (facts.thought || facts.after >= facts.committed);
        let action = deferred_fragment(facts);
        assert((action == DeferredFragment::Gap) == !owned);
        assert((action == DeferredFragment::Keep) == (owned && same_stream && in_range));
    }

    pub fn check_replay_retry(budget: ReplayRetryBudget, before_deadline: bool, recoverable: bool) {
        let first = replay_retry(ReplayRetryBudget::Available, true, true);
        assert(first == Some(ReplayRetryBudget::Spent)); // checks replay_retry_rule with check_replay_retry in capture_and_custody_recovery_share_one_extra_read_in_both_orders
        if let Some(budget) = first {
            let second = replay_retry(budget, true, true);
            assert(second.is_none());
        }
        let late = replay_retry(ReplayRetryBudget::Available, false, true);
        assert(late.is_none());
        let unrecoverable = replay_retry(ReplayRetryBudget::Available, true, false);
        assert(unrecoverable.is_none());

        let next = replay_retry(budget, before_deadline, recoverable);
        assert(next.is_some() == (budget == ReplayRetryBudget::Available && before_deadline && recoverable));
        if let Some(remaining) = next {
            assert(remaining == ReplayRetryBudget::Spent);
            let again = replay_retry(remaining, before_deadline, recoverable);
            assert(again.is_none());
        }
    }

    pub fn check_replay_read_deadline(position: Ordering) {
        let equal = replay_read_before_deadline(Ordering::Equal);
        assert(!equal); // checks replay_read_deadline_rule with check_replay_read_deadline in recapture_uses_remaining_time_and_does_not_install_after_deadline
        let early = replay_read_before_deadline(Ordering::Less);
        assert(early);
        let late = replay_read_before_deadline(Ordering::Greater);
        assert(!late);

        let can_read = replay_read_before_deadline(position);
        assert(can_read == (position == Ordering::Less));
    }

    pub fn check_replay_timeout(grant_position: Option<Ordering>) {
        let expired = replay_timeout(Some(Ordering::Equal));
        assert(expired == ReplayTimeout::ExpiredGrant); // checks replay_timeout_rule with check_replay_timeout in expired_grant_takes_precedence_over_read_deadline
        let current = replay_timeout(Some(Ordering::Less));
        assert(current == ReplayTimeout::ReadDeadline);
        let absent = replay_timeout(None);
        assert(absent == ReplayTimeout::ReadDeadline);

        let timeout = replay_timeout(grant_position);
        assert((timeout == ReplayTimeout::ExpiredGrant)
            == (grant_position.is_some() && grant_position != Some(Ordering::Less)));
    }

    pub fn check_replay_frame(expected: u64, sequence: u64) {
        let gap = replay_frame(19, 20);
        assert(gap == ReplayFrame::Gap); // checks replay_frame_rule with check_replay_frame in replay_ids_are_stable_and_queue_failure_is_durable_and_retrievable
        let duplicate = replay_frame(19, 18);
        assert(duplicate == ReplayFrame::Duplicate);
        let exact = replay_frame(19, 19);
        assert(exact == ReplayFrame::Send(20));
        let no_successor = replay_frame(u64::MAX, u64::MAX);
        assert(no_successor == ReplayFrame::Gap);

        let action = replay_frame(expected, sequence);
        assert((action == ReplayFrame::Duplicate) == (sequence < expected));
        assert((action == ReplayFrame::Gap) == (sequence > expected || (sequence == expected && sequence == u64::MAX)));
        if let ReplayFrame::Send(next) = action {
            assert(sequence == expected);
            assert(next as int == expected as int + 1);
            let repeated = replay_frame(next, sequence);
            assert(repeated == ReplayFrame::Duplicate);
        }
    }

    pub fn check_response_page_cursor(after: Option<u64>, last: Option<u64>) {
        let ahead = response_page_cursor(Some(7), Some(6));
        assert(!ahead);
        let missing = response_page_cursor(Some(0), None);
        assert(!missing);
        let edge = response_page_cursor(Some(7), Some(7));
        assert(edge); // checks response_page_cursor_rule with check_response_page_cursor in replay_refuses_ambiguous_cursors_and_invalid_queries_without_changing_work
        let initial = response_page_cursor(None, None);
        assert(initial);

        let accepted = response_page_cursor(after, last);
        if let Some(cursor) = after {
            assert(accepted == (last.is_some() && cursor <= last.unwrap()));
        } else {
            assert(accepted);
        }
    }

    pub fn check_decoded_user_message(role: Option<&str>, kind: Option<Option<&str>>, extra: bool) {
        proof! {
            reveal_strlit("user");
            reveal_strlit("assistant");
            reveal_strlit("message");
        }
        let sender = user_message_input(Some("assistant"), None, false);
        assert(!sender); // checks user_message_rule with check_decoded_user_message in responses_v1_validates_decoded_user_input_before_stream_options
        let null_kind = user_message_input(Some("user"), Some(None), false);
        assert(!null_kind);
        let user = user_message_input(Some("user"), Some(Some("message")), false);
        assert(user);

        let accepted = user_message_input(role, kind, extra);
        if accepted {
            assert(!extra && role.is_some() && role.unwrap()@ == "user"@);
            assert(kind.is_none() || (kind.unwrap().is_some() && kind.unwrap().unwrap()@ == "message"@));
        }
    }

    pub fn check_input_text_kind(kind: Option<&str>, extra: bool) {
        proof! {
            reveal_strlit("input_text");
            reveal_strlit("text");
        }
        let with_extra_field = input_text_kind(Some("input_text"), true);
        assert(!with_extra_field);
        let wrong = input_text_kind(Some("text"), false);
        assert(!wrong); // checks input_text_kind_rule with check_input_text_kind in responses_v1_validates_decoded_user_input_before_stream_options
        let input = input_text_kind(Some("input_text"), false);
        assert(input);

        let accepted = input_text_kind(kind, extra);
        assert(accepted == (!extra && kind.is_some() && kind.unwrap()@ == "input_text"@));
    }

    pub fn check_responses_input_text(text: &str) {
        proof! {
            reveal_strlit("");
            reveal_strlit(" ");
        }
        let empty = responses_input_text("");
        assert(!empty);
        let whitespace = responses_input_text(" ");
        assert(whitespace); // checks responses_input_text_rule with check_responses_input_text in responses_v1_validates_decoded_user_input_before_stream_options

        let accepted = responses_input_text(text);
        assert(accepted == (text@.len() > 0));
    }

    pub fn check_agui_position(global: Option<u64>, turn: Option<u64>, local: Option<u64>) {
        let result = agui_query_position(Some(15), Some(13), Some(3));
        assert(result == Some((15, Some(13)))); // checks agui_position with check_agui_position in agui_refuses_conflicting_replay_positions
        let conflict = agui_query_position(Some(16), Some(13), Some(3));
        assert(conflict.is_none());
        let overflow = agui_query_position(None, Some(2), Some(u64::MAX));
        assert(overflow.is_none());

        let position = agui_query_position(global, turn, local);
        if let Some((after, selected_turn)) = position {
            assert(selected_turn == turn);
            if let Some(cursor) = global {
                assert(after == cursor);
            }
            if let Some(turn_id) = turn {
                assert(turn_id > 0 && after as int >= turn_id as int - 1);
                if let Some(offset) = local {
                    assert(after as int == turn_id as int - 1 + offset as int);
                }
            } else {
                assert(local.is_none());
            }
        }
    }

    pub fn check_agui_reconnect(query_after: u64, turn: Option<u64>, header: Option<u64>) {
        let result = agui_reconnect_position(15, Some(13), Some(12));
        assert(result == Some(12)); // checks agui_resume with check_agui_reconnect in agui_refuses_conflicting_replay_positions
        let before_turn = agui_reconnect_position(15, Some(13), Some(11));
        assert(before_turn.is_none());

        let resumed = agui_reconnect_position(query_after, turn, header);
        if let Some(after) = resumed {
            assert(after == header.unwrap_or(query_after));
        } else {
            assert(header.is_some() && turn.is_some());
            assert(turn.unwrap() == 0 || (header.unwrap() as int) < turn.unwrap() as int - 1);
        }
    }

    pub fn check_event_cursor(sequence: Option<u64>, head: u64, same_incarnation: bool) {
        let result = event_cursor(Some(20), 10, false);
        assert(result == Err(CursorRefusal::WrongIncarnation)); // checks event_cursor_rule with check_event_cursor in agent_event_refuses_a_foreign_cursor_before_its_bound
        let malformed = event_cursor(None, 10, false);
        assert(malformed == Err(CursorRefusal::Malformed));
        let at_head = event_cursor(Some(10), 10, true);
        assert(at_head == Ok(10));

        let result = event_cursor(sequence, head, same_incarnation);
        assert((result == Err(CursorRefusal::WrongIncarnation)) == (sequence.is_some() && !same_incarnation));
        if let Ok(event) = result {
            assert(sequence == Some(event) && same_incarnation && event <= head);
        }
    }

    pub fn check_page_cursor(after: Option<u64>, through: Option<u64>, head: u64, same_incarnation: bool) {
        let result = page_cursor(Some(20), Some(20), 10, true);
        assert(result == Err(CursorRefusal::Malformed)); // checks page_cursor_rule with check_page_cursor in agent_page_refuses_reversed_range_before_its_bound
        let wrong_incarnation = page_cursor(Some(20), Some(20), 10, false);
        assert(wrong_incarnation == Err(CursorRefusal::WrongIncarnation));
        let at_head = page_cursor(Some(9), Some(10), 10, true);
        assert(at_head == Ok((10, 9)));

        let result = page_cursor(after, through, head, same_incarnation);
        if let Ok((end, start)) = result {
            assert(same_incarnation && after == Some(start) && through == Some(end));
            assert(start < end <= head);
        }
    }

    pub fn check_page_coordinates(bytes: &[u8], expected: &[u8], head: u64) {
        reveal_with_fuel(decimal_value, 4);
        let mut wire = [b'a'; 73];
        wire[1] = b'g';
        wire[2] = b's';
        wire[3] = b'1';
        wire[4] = b'.';
        wire[69] = b'.';
        wire[70] = b'2';
        wire[71] = b'.';
        wire[72] = b'1';
        assert(wire@.take(5) =~= seq![b'a', b'g', b's', b'1', b'.']);
        let incarnation = [b'a'; 64];
        assert(wire@.subrange(5, 69) =~= incarnation@);
        assert forall|i: int| 0 <= i < incarnation@.len() implies #[trigger] incarnation@[i] == b'a' by {}
        assert(cursor_wire_valid(wire@, true));
        let ghost coordinates = wire@.skip(70);
        assert(coordinates =~= seq![b'2', b'.', b'1']);
        assert(coordinate_dot(coordinates, 1));
        assert forall|i: int| #[trigger] coordinate_dot(coordinates, i) implies i == 1 by {
            if i > 1 { assert(coordinates[1] == b'.'); }
        }
        let valid = parse_page_coordinates(&wire, &incarnation, 2);
        assert(valid == Ok((2, 1))); // checks page_coordinates_rule with check_page_coordinates in agent_page_refuses_reversed_range_before_its_bound
        let malformed = parse_page_coordinates(&[], &incarnation, 2);
        assert(malformed == Err(CursorRefusal::Malformed));

        let result = parse_page_coordinates(bytes, expected, head);
        if let Ok((through, after)) = result {
            assert(after < through <= head);
            assert(bytes@.subrange(5, 69) == expected@);
        }
    }

    pub fn check_incarnation(bytes: &[u8]) {
        let result = valid_incarnation(&[b'f'; 64]);
        assert(result); // checks incarnation_rule with check_incarnation in agent_event_refuses_an_uppercase_incarnation
        let letters: [u8; 64] = [b'F'; 64];
        let uppercase = valid_incarnation(&letters);
        assert(letters@[0] == 70);
        assert(!uppercase);
        let short = valid_incarnation(&[b'f'; 63]);
        assert(!short);

        let accepted = valid_incarnation(bytes);
        if accepted {
            assert(bytes@.len() == 64);
            assert forall|i: int| 0 <= i < bytes@.len() implies
                (b'0' <= #[trigger] bytes@[i] <= b'9' || b'a' <= bytes@[i] <= b'f') by {}
        }
    }

    pub fn check_responses_replay(query: Result<Option<u64>, ()>, header: ReplayHeader) {
        let refusal = responses_replay_cursor(Err(()), ReplayHeader::Multiple);
        assert(refusal == Err(ReplayRefusal::Query)); // checks responses_replay_rule with check_responses_replay in responses_replay_preserves_typed_refusal_order
        let conflict = responses_replay_cursor(Ok(Some(9)), ReplayHeader::Sequence(10));
        assert(conflict == Err(ReplayRefusal::Disagreement));
        let accepted = responses_replay_cursor(Ok(Some(10)), ReplayHeader::Sequence(10));
        assert(accepted == Ok(Some(10)));

        let ghost multiple = header is Multiple;
        let ghost invalid = header is Invalid;
        let result = responses_replay_cursor(query, header);
        assert((result == Err(ReplayRefusal::Query)) == query.is_err());
        assert((result == Err(ReplayRefusal::MultipleHeaders)) == (query.is_ok() && multiple));
        assert((result == Err(ReplayRefusal::InvalidHeader)) == (query.is_ok() && invalid));
    }

    pub fn check_event_coordinates(bytes: &[u8], expected: &[u8], head: u64, page: bool) {
        reveal_with_fuel(decimal_value, 4);
        let mut wire = [b'a'; 70];
        wire[1] = b'g';
        wire[2] = b'1';
        wire[3] = b'.';
        wire[68] = b'.';
        wire[69] = b'2';
        assert(wire@.take(4) =~= seq![b'a', b'g', b'1', b'.']);
        let incarnation = [b'a'; 64];
        assert(wire@.subrange(4, 68) =~= incarnation@);
        assert forall|i: int| 0 <= i < incarnation@.len() implies #[trigger] incarnation@[i] == b'a' by {}
        assert(cursor_wire_valid(wire@, false));
        assert(wire@.skip(69) =~= seq![b'2']);
        let exact = parse_event_coordinates(&wire, &incarnation, 2);
        assert(exact == Ok(2)); // checks event_coordinates_rule with check_event_coordinates in agent_event_refuses_an_uppercase_incarnation
        let beyond = parse_event_coordinates(&wire, &incarnation, 1);
        assert(beyond == Err(CursorRefusal::BeyondHead));
        let fields = cursor_fields(&wire, false);
        assert(fields.is_some() && fields.unwrap().1@ == seq![b'2']); // checks cursor_fields_rule with check_event_coordinates in agent_event_refuses_an_uppercase_incarnation
        assert(fields.unwrap().0@ == incarnation@);
        let truncated = cursor_fields(&[], false);
        assert(truncated.is_none());

        let result = parse_event_coordinates(bytes, expected, head);
        if let Ok(sequence) = result {
            assert(sequence <= head && bytes@.subrange(4, 68) == expected@);
        }
        let slices = cursor_fields(bytes, page);
        if let Some((identity, suffix)) = slices {
            let ghost prefix_bytes = if page { 5int } else { 4int };
            assert(identity@ == bytes@.subrange(prefix_bytes, prefix_bytes + 64));
            assert(suffix@ == bytes@.skip(prefix_bytes + 65));
        }
    }

    pub fn check_coordinate_separator(input: &[u8]) {
        let bytes = [b'2', b'.', b'1', b'.', b'0'];
        let first = coordinate_separator(&bytes);
        assert(first == Some(1)); // checks coordinate_separator_rule with check_coordinate_separator in agent_page_refuses_reversed_range_before_its_bound
        let missing = coordinate_separator(&[b'2']);
        assert(missing.is_none());

        let separator = coordinate_separator(input);
        if let Some(index) = separator {
            assert((index as int) < input@.len() && input@[index as int] == b'.');
            assert forall|i: int| 0 <= i < index implies #[trigger] input@[i] != b'.' by {}
        }
    }

    pub fn check_equal_cursor_bytes(left: &[u8], right: &[u8]) {
        let different = equal_cursor_bytes(&[b'a', b'b'], &[b'b', b'b']);
        assert(!different); // checks equal_cursor_bytes_rule with check_equal_cursor_bytes in agent_event_refuses_a_foreign_cursor_before_its_bound
        let identical = equal_cursor_bytes(&[b'a', b'b'], &[b'a', b'b']);
        assert(identical);
        let different_length = equal_cursor_bytes(&[b'a', b'b'], &[b'a']);
        assert(!different_length);

        let equal = equal_cursor_bytes(left, right);
        assert(equal == (left@ == right@));
    }

    pub fn check_cursor_shape(byte_len: usize, prefix_matches: bool, identity: &[u8]) {
        let incarnation = [b'a'; 64];
        assert forall|i: int| 0 <= i < incarnation@.len() implies #[trigger] incarnation@[i] == b'a' by {}
        let boundary = cursor_shape_matches(128, true, &incarnation);
        assert(boundary); // checks cursor_shape_rule with check_cursor_shape in agent_event_refuses_an_uppercase_incarnation
        let oversized = cursor_shape_matches(129, true, &incarnation);
        assert(!oversized);
        let prefix = cursor_shape_matches(128, false, &incarnation);
        assert(!prefix);

        let accepted = cursor_shape_matches(byte_len, prefix_matches, identity);
        if accepted {
            assert(byte_len <= 128 && prefix_matches && identity@.len() == 64);
        }
    }

    pub fn check_event_query(byte_len: usize) {
        let fits = event_query_fits(1024);
        assert(fits); // checks event_query_rule with check_event_query in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = event_query_fits(1025);
        assert(!too_many);

        let accepted = event_query_fits(byte_len);
        assert(accepted == (byte_len <= 1_024));
    }

    pub fn check_snapshot_limit(decoded: Option<u64>) {
        let limit = snapshot_limit(Some(200));
        assert(limit == Some(200)); // checks snapshot_limit_rule with check_snapshot_limit in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = snapshot_limit(Some(201));
        assert(too_many.is_none());
        let zero = snapshot_limit(Some(0));
        assert(zero.is_none());

        let accepted = snapshot_limit(decoded);
        if let Some(limit) = accepted {
            assert(1 <= limit <= 200 && decoded == Some(limit as u64));
        } else {
            assert(decoded.is_none() || decoded == Some(0) || decoded.unwrap() > 200);
        }
    }

    pub fn check_tail_query(follow: Option<bool>, query: Option<&str>, header: TailHeader<'_>) {
        let invalid_follow = tail_query(None, Some("ag1.fixture.1"), TailHeader::Invalid);
        assert(invalid_follow == Err(TailRefusal::Query)); // checks tail_query_rule with check_tail_query in agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources
        let repeated = tail_query(Some(false), None, TailHeader::Repeated);
        assert(repeated == Err(TailRefusal::Query));
        let conflict = tail_query(Some(false), Some("ag1.fixture.1"), TailHeader::Cursor("ag1.fixture.2"));
        proof! {
            reveal_strlit("ag1.fixture.1");
            reveal_strlit("ag1.fixture.2");
        }
        assert(conflict == Err(TailRefusal::Cursor));
        let matching = tail_query(Some(false), Some("ag1.fixture.1"), TailHeader::Cursor("ag1.fixture.1"));
        assert(matching == Ok((Some("ag1.fixture.1"), false)));

        let ghost repeated = header is Repeated;
        let parsed = tail_query(follow, query, header);
        assert((parsed == Err(TailRefusal::Query)) == (follow.is_none() || repeated));
        if let Ok((cursor, use_subscription)) = parsed {
            assert(follow == Some(use_subscription));
            if query.is_some() {
                assert(cursor == query);
            }
        }
    }

    pub fn check_initial_paged_replay(after: Option<u64>) {
        let full = initial_paged_replay(Some(u64::MAX));
        assert(full.is_none()); // checks initial_paged_replay_rule with check_initial_paged_replay in responses_paged_replay_refuses_a_cursor_without_a_successor
        let last = initial_paged_replay(Some(u64::MAX - 1));
        assert(last == Some(u64::MAX));
        let first = initial_paged_replay(None);
        assert(first == Some(0));

        let next = initial_paged_replay(after);
        assert(next.is_none() == (after == Some(u64::MAX)));
        if let Some(previous) = after {
            if let Some(next) = next {
                assert(next as int == previous as int + 1);
            }
        } else {
            assert(next == Some(0));
        }
    }

    pub fn check_launch_step(previous: u64, requested: &str, observed: &str, sequence: u64) {
        proof! { reveal_strlit("lch_one"); reveal_strlit("lch_two"); }
        let duplicate = launch_step(7, "lch_one", "lch_one", 7);
        assert(duplicate.is_none()); // checks launch_step_rule with check_launch_step in agui_launch_replay_refuses_unordered_rows
        let foreign = launch_step(7, "lch_one", "lch_two", 8);
        assert(foreign.is_none());
        let after_gap = launch_step(7, "lch_one", "lch_one", 10);
        assert(after_gap == Some(10));

        let next = launch_step(previous, requested, observed, sequence);
        assert(next.is_some() == (requested@ == observed@ && sequence > previous));
        if next.is_some() {
            assert(next == Some(sequence));
        }
    }

    pub fn check_decimal_cursor(input: &[u8]) {
        reveal_with_fuel(decimal_value, 22);
        let bytes = [49u8, 50u8];
        let result = parse_decimal_bytes(&bytes);
        assert(bytes@ == seq![49u8, 50u8]);
        assert(result == Some(12)); // checks decimal_cursor_rule with check_decimal_cursor in agui_decimal_cursor_overflow_is_refused
        let padded = [48u8, 48u8];
        let result = parse_decimal_bytes(&padded);
        assert(padded@ == seq![48u8, 48u8]);
        assert(result.is_none());
        let max = [49u8, 56u8, 52u8, 52u8, 54u8, 55u8, 52u8, 52u8, 48u8, 55u8, 51u8, 55u8, 48u8, 57u8, 53u8, 53u8, 49u8, 54u8, 49u8, 53u8];
        let result = parse_decimal_bytes(&max);
        assert(max@ == seq![49u8, 56u8, 52u8, 52u8, 54u8, 55u8, 52u8, 52u8, 48u8, 55u8, 51u8, 55u8, 48u8, 57u8, 53u8, 53u8, 49u8, 54u8, 49u8, 53u8]);
        assert(result == Some(u64::MAX));

        let parsed = parse_decimal_bytes(input);
        if parsed.is_some() {
            assert(input@.len() > 0);
            assert(input@.len() == 1 || input@[0] != b'0');
        }
    }

    pub fn check_decimal_string(input: &str) {
        reveal_with_fuel(decimal_value, 4);
        proof! {
            reveal_strlit("12");
            reveal_strlit("01");
            assert("12"@ =~= seq!['1', '2']);
            assert("01"@ =~= seq!['0', '1']);
            is_ascii_spec_bytes("12");
            is_ascii_spec_bytes("01");
            assert("12".spec_bytes() =~= seq![49u8, 50u8]);
            assert("01".spec_bytes() =~= seq![48u8, 49u8]);
        }
        let value = parse_decimal("12");
        assert(value == Some(12)); // checks decimal_string_rule with check_decimal_string in agui_decimal_cursor_overflow_is_refused
        let leading_zero = parse_decimal("01");
        assert(leading_zero.is_none());

        let parsed = parse_decimal(input);
        let bytes = parse_decimal_bytes(input.as_bytes());
        assert(parsed == bytes);
    }

    pub fn check_percent_encoding(bytes: &[u8], at: usize) {
        let incomplete = [b'%', b'3'];
        assert(!percent_triplet_at(incomplete@, 0));
        let refused = well_formed_percent_encoding(&incomplete);
        assert(!refused); // checks percent_encoding_rule with check_percent_encoding in agui_launch_replay_checks_percent_encoded_query_fields

        let well_formed = [b'%', b'6', b'c'];
        assert forall|i: int| 0 <= i < well_formed@.len() implies #[trigger] percent_triplet_at(well_formed@, i) by {
            assert(well_formed@ == seq![b'%', b'6', b'c']);
        }
        let accepted = well_formed_percent_encoding(&well_formed);
        assert(accepted);

        let non_hex = [b'%', b'3', b'g'];
        assert(!percent_triplet_at(non_hex@, 0));
        let refused = well_formed_percent_encoding(&non_hex);
        assert(!refused);

        let valid = well_formed_percent_encoding(bytes);
        proof! {
            if valid && (at as int) < bytes@.len() && bytes@[at as int] == b'%' {
                assert(percent_triplet_at(bytes@, at as int));
                assert(at as int + 2 < bytes@.len());
            }
        }
    }

    pub fn check_response_id_fields(agent: &str, turn: &str) {
        reveal_with_fuel(decimal_value, 4);
        proof! {
            reveal_strlit("agt_a");
            reveal_strlit("agt_");
            reveal_strlit("1");
            reveal_strlit("0");
            is_ascii_spec_bytes("agt_a");
            is_ascii_spec_bytes("agt_");
            is_ascii_spec_bytes("1");
            is_ascii_spec_bytes("0");
            assert("agt_a".spec_bytes() =~= seq![b'a', b'g', b't', b'_', b'a']);
            assert("agt_a".spec_bytes().take(4) =~= seq![b'a', b'g', b't', b'_']);
            assert("agt_".spec_bytes() =~= seq![b'a', b'g', b't', b'_']);
            assert("1".spec_bytes() =~= seq![49u8]);
            assert("0".spec_bytes() =~= seq![48u8]);
        }
        let zero = response_id_fields("agt_a", "0");
        assert(zero.is_none()); // checks response_id_fields_rule with check_response_id_fields in responses_v1_ids_keep_the_agent_and_canonical_positive_turn
        let positive = response_id_fields("agt_a", "1");
        assert(positive == Some(("agt_a", 1)));
        let empty_id = response_id_fields("agt_", "1");
        assert(empty_id.is_none());

        let result = response_id_fields(agent, turn);
        if let Some((id, turn_number)) = result {
            assert(id == agent && turn_number > 0);
            assert(id.spec_bytes().len() > 4);
            assert(id.spec_bytes().take(4) == seq![b'a', b'g', b't', b'_']);
        }
    }

    pub fn check_binding_principal(matches_caller: bool, expected: Option<u64>, current: u64) {
        let foreign = matches_binding_principal(false, Some(7), 7);
        assert(!foreign); // checks binding_principal_rule with check_binding_principal in binding_aliases_and_agent_ids_share_receipts_and_conceal_foreign_conversations
        let stale = matches_binding_principal(true, Some(8), 7);
        assert(!stale);
        let exact = matches_binding_principal(true, Some(7), 7);
        assert(exact);
        let unpinned = matches_binding_principal(true, None, 7);
        assert(unpinned);

        let accepted = matches_binding_principal(matches_caller, expected, current);
        assert(accepted == (matches_caller && (expected.is_none() || expected == Some(current))));
    }

    pub fn check_binding_service(source: BindingSource, service: Option<u64>) {
        let direct = binding_service(BindingSource::Retained, Some(17u64));
        assert(direct == Ok(None)); // checks binding_service_rule with check_binding_service in binding_conceals_matching_subject_with_a_different_capability_set
        let bound = binding_service(BindingSource::Binding, Some(17u64));
        assert(bound == Ok(Some(17)));
        let unavailable = binding_service::<u64>(BindingSource::Binding, None);
        assert(unavailable == Err(BindingServiceUnavailable));

        let selected = binding_service(source, service);
        assert(selected.is_err() == (source is Binding && service.is_none()));
        assert((selected == Ok(None)) == !(source is Binding));
        if matches!(source, BindingSource::Binding) && service.is_some() {
            assert(selected == Ok(service));
        }
    }

    pub fn check_binding_resolution(
        subject: &str, owner_subject: &str, grants: &[u8], owner_grants: &[u8],
        generation: u64, expected: Option<u64>, requested: u64, event: Option<u64>,
    ) {
        proof! {
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let wanted = [2u8, 4u8];
        let different = [2u8, 7u8];
        let owner = StoredBindingOwner { subject: "owner", authorization: &wanted, generation: 7 };
        let foreign = binding_resolution(
            BindingCaller { subject: "other", authorization: &wanted },
            owner, Some(7), 23u64, Some(91u64),
        );
        assert(foreign.is_err());
        let stale = binding_resolution(
            BindingCaller { subject: "owner", authorization: &wanted },
            StoredBindingOwner { subject: "owner", authorization: &wanted, generation: 7 },
            Some(6), 23u64, Some(91u64),
        );
        assert(stale.is_err());
        let different_authority = binding_resolution(
            BindingCaller { subject: "owner", authorization: &different },
            StoredBindingOwner { subject: "owner", authorization: &wanted, generation: 7 },
            Some(7), 23u64, Some(91u64),
        );
        assert(different_authority.is_err()); // checks binding_resolution_rule with check_binding_resolution in binding_conceals_matching_subject_with_a_different_capability_set
        let exact = binding_resolution(
            BindingCaller { subject: "owner", authorization: &wanted },
            StoredBindingOwner { subject: "owner", authorization: &wanted, generation: 7 },
            Some(7), 23u64, Some(91u64),
        );
        assert(exact == Ok(BindingResolution::ResolveThenBind(23, 91)));
        let direct = binding_resolution::<u64, u64>(
            BindingCaller { subject: "owner", authorization: &wanted },
            StoredBindingOwner { subject: "owner", authorization: &wanted, generation: 7 },
            None, 23, None,
        );
        assert(direct == Ok(BindingResolution::Resolve(23)));

        let plan = binding_resolution(
            BindingCaller { subject, authorization: grants },
            StoredBindingOwner { subject: owner_subject, authorization: owner_grants, generation },
            expected, requested, event,
        );
        assert(plan.is_ok() == (subject@ == owner_subject@ && grants@ == owner_grants@
            && (expected.is_none() || expected == Some(generation))));
        if plan.is_ok() {
            if let Some(original) = event {
                assert(plan == Ok(BindingResolution::ResolveThenBind(requested, original)));
            } else {
                assert(plan == Ok(BindingResolution::Resolve(requested)));
            }
        }
    }

    pub fn check_fragment_release(
        event_wake: bool, buffered: (Option<u64>, Option<u64>), current: (Option<u64>, Option<u64>),
    ) {
        let changed = decide_fragment_release(true, (Some(1), Some(3)), (Some(2), Some(3)));
        assert(changed == FragmentRelease::Defer { catch_up: true }); // checks live_release_rule with check_fragment_release in runtime_race_gaps_stale_fragments_after_durable_catchup
        let completed = decide_fragment_release(false, (Some(2), Some(3)), (Some(2), None));
        assert(completed == FragmentRelease::Defer { catch_up: false });
        let unchanged = decide_fragment_release(true, (None, None), (None, None));
        assert(unchanged == FragmentRelease::Deliver);

        let action = decide_fragment_release(event_wake, buffered, current);
        assert((action == FragmentRelease::Deliver) == (buffered == current));
        if let FragmentRelease::Defer { catch_up } = action {
            assert(catch_up == event_wake);
        }
    }

    pub fn check_indexed_text_delta(offset: u32, bytes: usize, before: (u64, u32), after: (u64, u32)) {
        let shifted = indexed_text_delta_matches(3, 2, (1, 4), (2, 5));
        assert(!shifted); // checks indexed_text_delta_rule with check_indexed_text_delta in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let wrong_end = indexed_text_delta_matches(4, 2, (1, 4), (2, 5));
        assert(!wrong_end);
        let exact = indexed_text_delta_matches(4, 2, (1, 4), (2, 6));
        assert(exact);

        let matches = indexed_text_delta_matches(offset, bytes, before, after);
        if matches {
            assert(after.0 > before.0);
            assert(offset == before.1 && after.1 as int - before.1 as int == bytes as int);
        }
    }

    pub fn check_indexed_tool_position(expected: (u64, u64), observed: (u64, u64)) {
        let different_ordinal = indexed_tool_position_matches((7, 2), (7, 3));
        assert(!different_ordinal); // checks tool_position_rule with check_indexed_tool_position in invalid_tool_references_cannot_change_current_output_or_replay
        let different_start = indexed_tool_position_matches((7, 2), (8, 2));
        assert(!different_start);
        let same = indexed_tool_position_matches((7, 2), (7, 2));
        assert(same);

        let matches = indexed_tool_position_matches(expected, observed);
        assert(matches == (expected.0 == observed.0 && expected.1 == observed.1));
    }

    pub fn check_external_approval_projection(requested: bool, can_review: bool, event: ApprovalEvent) {
        let unnegotiated = external_approval_projection(false, true, ApprovalEvent::Requested);
        assert(unnegotiated == ApprovalProjection::Refuse); // checks approval_projection_rule with check_external_approval_projection in external_wait_snapshot_and_sse_require_acknowledged_capability
        let reader = external_approval_projection(true, false, ApprovalEvent::Requested);
        assert(reader == ApprovalProjection::ClearInbox);
        let reviewer = external_approval_projection(true, true, ApprovalEvent::Requested);
        assert(reviewer == ApprovalProjection::ShowInbox);
        let resolved = external_approval_projection(false, false, ApprovalEvent::Resolved);
        assert(resolved == ApprovalProjection::Refuse);

        let ghost approval = !(event is Other);
        let ghost inbox = event is Requested;
        let result = external_approval_projection(requested, can_review, event);
        assert((result == ApprovalProjection::Refuse) == (!requested && approval));
        assert((result == ApprovalProjection::ShowInbox) == (requested && can_review && inbox));
    }

    pub fn check_indexed_final_text(bytes: usize, open: u32, before: (u64, u64), after: (u64, u64)) {
        let shortened = indexed_final_text(5, 6, (1, 1), (2, 2));
        assert(shortened.is_none()); // checks indexed_final_text_rule with check_indexed_final_text in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let exact = indexed_final_text(6, 6, (1, 1), (2, 2));
        assert(exact == Some(FinalText::CloseOpen));
        let empty = indexed_final_text(0, 0, (1, 1), (2, 1));
        assert(empty == Some(FinalText::Standalone));

        let action = indexed_final_text(bytes, open, before, after);
        if let Some(final_text) = action {
            assert(after.0 > before.0);
            assert(after.1 as int - before.1 as int == if bytes == 0 { 0int } else { 1int });
            if let FinalText::CloseOpen = final_text {
                assert(open > 0 && bytes as int == open as int);
            }
        }
    }

    pub fn check_event_context_key(present: bool, caller: u64, source: BindingSource) {
        let other = require_event_context_key(EventContextCaller::Authenticated {
            caller: 7u64, source: BindingSource::Independent,
        });
        assert(other == Err(EventContextKeyRefusal::BindingRequired)); // checks event_context_key_rule with check_event_context_key in event_context_distinguishes_missing_and_non_binding_credentials
        let missing = require_event_context_key::<u64>(EventContextCaller::Missing);
        assert(missing == Err(EventContextKeyRefusal::Unauthenticated));
        let binding = require_event_context_key(EventContextCaller::Authenticated {
            caller: 7u64, source: BindingSource::Binding,
        });
        assert(binding == Ok(7));

        let input = if present {
            EventContextCaller::Authenticated { caller, source }
        } else {
            EventContextCaller::Missing
        };
        let access = require_event_context_key(input);
        assert((access == Ok(caller)) == (present && source is Binding));
        assert((access == Err(EventContextKeyRefusal::Unauthenticated)) == !present);
        assert((access == Err(EventContextKeyRefusal::BindingRequired)) == (present && !(source is Binding)));
    }

    pub fn check_event_context_version(envelope: u16, activity: Option<u64>) {
        let wrong = event_context_versions_match(1, Some(2));
        assert(!wrong); // checks event_context_version_rule with check_event_context_version in event_context_requires_integer_schema_version_one_at_both_levels
        let omitted = event_context_versions_match(1, None);
        assert(!omitted);
        let old = event_context_versions_match(2, Some(1));
        assert(!old);
        let accepted = event_context_versions_match(1, Some(1));
        assert(accepted);

        let accepted = event_context_versions_match(envelope, activity);
        assert(accepted == (envelope == 1 && activity == Some(1)));
    }

    pub fn check_launch_page(requested: &str, rows: &[(&str, u64)], after: u64, limit: u16) {
        proof! { reveal_strlit("lch_one"); reveal_strlit("lch_two"); }
        let duplicate = [("lch_one", 2u64), ("lch_one", 2u64)];
        assert(duplicate@ == seq![("lch_one", 2u64), ("lch_one", 2u64)]);
        let matched = launch_page_matches("lch_one", &duplicate, 1, 2);
        assert(!matched); // checks launch_page_rule with check_launch_page in agui_launch_replay_refuses_unordered_rows
        let exact = [("lch_one", 2u64), ("lch_one", 5u64)];
        assert forall|i: int| 0 <= i < exact@.len() implies exact@[i].0@ == "lch_one"@ && exact@[i].1 > (if i == 0 { 1 } else { exact@[i-1].1 }) by {
            assert(exact@ == seq![("lch_one", 2u64), ("lch_one", 5u64)]);
        }
        let matched = launch_page_matches("lch_one", &exact, 1, 2);
        assert(matched);
        let oversized = launch_page_matches("lch_one", &exact, 1, 1);
        assert(!oversized);

        let foreign = [("lch_one", 2u64), ("lch_two", 5u64)];
        let mixed = launch_page_matches("lch_one", &foreign, 1, 2);
        assert(!mixed);

        let accepted = launch_page_matches(requested, rows, after, limit);
        if accepted {
            assert(rows@.len() <= limit);
            proof! {
                if rows@.len() > 0 {
                    assert(rows@[0].0@ == requested@ && rows@[0].1 > after);
                }
            }
            assert forall|i: int| 0 < i < rows@.len() implies
                (#[trigger] rows@[i]).0@ == requested@ && rows@[i].1 > rows@[i - 1].1 by {}
        }
    }

    pub fn check_launch_cursor_source(header: Option<u64>, requested: Option<u64>) {
        let resumed = launch_cursor_source(Some(5), Some(6));
        assert(resumed == 5); // checks launch_cursor_source_rule with check_launch_cursor_source in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let query = launch_cursor_source(None, Some(6));
        assert(query == 6);
        let missing = launch_cursor_source(None, None);
        assert(missing == 0);

        let selected = launch_cursor_source(header, requested);
        if let Some(last_event) = header {
            assert(selected == last_event);
        } else {
            assert(selected == requested.unwrap_or(0));
        }
    }

    pub fn check_launch_page_limit(decoded: Option<u64>, limit: u16) {
        let maximum = launch_page_limit(Some(200), 200);
        assert(maximum == Some(200)); // checks launch_page_limit_rule with check_launch_page_limit in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let oversized = launch_page_limit(Some(201), 200);
        assert(oversized.is_none());
        let zero = launch_page_limit(Some(0), 200);
        assert(zero.is_none());

        let accepted = launch_page_limit(decoded, limit);
        if let Some(n) = accepted {
            assert(1 <= n <= limit && decoded == Some(n as u64));
        } else {
            assert(decoded.is_none() || decoded == Some(0) || decoded.unwrap() > limit);
        }
    }

    pub fn check_launch_id(bytes: &[u8]) {
        let short = launch_id_fits(&[b'l', b'c', b'h', b'_']);
        assert(!short); // checks launch_id_rule with check_launch_id in invalid_launch_identifiers_are_refused_before_the_store_read
        let invalid = launch_id_fits(&[b'l', b'c', b'h', b'_', b'.']);
        assert(!invalid);
        let accepted = [b'l', b'c', b'h', b'_', b'A'];
        assert(accepted@.take(4) =~= seq![b'l', b'c', b'h', b'_']);
        let valid = launch_id_fits(&accepted);
        assert(valid);

        let parsed = launch_id_fits(bytes);
        if parsed {
            assert(5 <= bytes@.len() <= 128);
            assert(bytes@.take(4) == seq![b'l', b'c', b'h', b'_']);
        }
    }

    pub fn check_decoded_query_field(allowed: &[&str], seen: &[&str], key: &str) {
        proof! { reveal_strlit("limit"); reveal_strlit("follow"); }
        let endpoints = ["limit"];
        let duplicate = decoded_query_field_valid(&endpoints, &endpoints, "limit");
        assert(!duplicate); // checks query_field_rule with check_decoded_query_field in agent_event_query_and_snapshot_limit_are_bounded
        let unknown = decoded_query_field_valid(&endpoints, &[], "follow");
        assert(!unknown);
        let empty: [&str; 0] = [];
        let first = decoded_query_field_valid(&endpoints, &empty, "limit");
        assert(endpoints@[0]@ == "limit"@);
        assert(empty@.len() == 0);
        assert(first);
        let accepted = decoded_query_field_valid(allowed, seen, key);
        assert(accepted == ((exists|i: int| 0 <= i < allowed@.len() && #[trigger] allowed@[i]@ == key@)
            && (forall|i: int| 0 <= i < seen@.len() ==> #[trigger] seen@[i]@ != key@)));
    }

    pub fn check_agent_snapshot_default(value: Option<&str>) {
        let absent = agent_snapshot_default(None);
        assert(absent == Some(100)); // checks agent_snapshot_default_rule with check_agent_snapshot_default in agent_event_query_and_snapshot_limit_are_bounded
        let empty = agent_snapshot_default(Some(""));
        proof! { reveal_strlit(""); }
        assert(empty.is_none());
        let result = agent_snapshot_default(value);
        if let Some(text) = value {
            let ghost n = decoded_decimal_bytes(text.spec_bytes());
            assert(result.is_some() == (n.is_some() && 1 <= n->Some_0 <= 200));
            if let Some(limit) = result {
                assert(n == Some(limit as u64));
            }
        } else {
            assert(result == Some(100));
        }
    }

    pub fn check_agent_follow_default(value: Option<&str>) {
        let absent = agent_follow_default(None);
        assert(absent == Some(true)); // checks agent_follow_default_rule with check_agent_follow_default in agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources
        let invalid = agent_follow_default(Some("1"));
        proof! { reveal_strlit("1"); reveal_strlit("true"); reveal_strlit("false"); }
        assert(invalid.is_none());
        let disabled = agent_follow_default(Some("false"));
        assert(disabled == Some(false));
        let result = agent_follow_default(value);
        assert((result == Some(true)) == (value is None || value->Some_0@ == "true"@));
        assert((result == Some(false)) == (value is Some && value->Some_0@ == "false"@));
    }

    pub fn check_agent_ui_transport(flag: bool, responses: bool, controls: bool, recorder: bool) {
        let missing = agent_ui_transport(true, true, true, false);
        assert(!missing.enabled && !missing.live_fragments); // checks agent_ui_transport_rule with check_agent_ui_transport in agent_ui_requires_all_routes_and_a_recorder
        let full = agent_ui_transport(true, true, true, true);
        assert(full.enabled && full.live_fragments);
        let partial = agent_ui_transport(false, true, true, true);
        assert(!partial.enabled && partial.live_fragments);
        let result = agent_ui_transport(flag, responses, controls, recorder);
        assert(result.enabled == (flag && responses && controls && recorder));
        assert(result.live_fragments == recorder);
    }

    pub fn check_agent_wake_floor(nanos: u128) {
        let short = agent_wake_floor(99_999_999);
        assert(short == Some(100)); // checks agent_wake_floor_rule with check_agent_wake_floor in agent_ui_requires_all_routes_and_a_recorder
        let exact = agent_wake_floor(100_000_000);
        assert(exact.is_none());
        let result = agent_wake_floor(nanos);
        assert((result == Some(100)) == (nanos < 100_000_000));
        assert(result.is_none() == (nanos >= 100_000_000));
    }

    pub fn check_replay_boolean(input: &str) {
        let exact = parse_replay_boolean("false");
        assert(exact == Some(false)); // checks boolean_query_rule with check_replay_boolean in agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources
        let numeric = parse_replay_boolean("0");
        proof! { reveal_strlit("0"); reveal_strlit("true"); reveal_strlit("false"); }
        assert(numeric.is_none());

        let value = parse_replay_boolean(input);
        assert((value == Some(true)) == (input@ == "true"@));
        assert((value == Some(false)) == (input@ == "false"@));
    }

    pub fn check_response_metadata_count(count: usize) {
        let last = response_metadata_count_fits(16);
        assert(last); // checks response_metadata_count_rule with check_response_metadata_count in responses_v1_metadata_refusals_preserve_pair_count_and_character_limits
        let excess = response_metadata_count_fits(17);
        assert(!excess);

        let accepted = response_metadata_count_fits(count);
        assert(accepted == (count <= 16));
    }

    pub fn check_response_metadata_pair(key_chars: usize, value_chars: usize) {
        let excess = response_metadata_pair_fits(65, 512);
        assert(!excess); // checks response_metadata_pair_rule with check_response_metadata_pair in responses_v1_metadata_refusals_preserve_pair_count_and_character_limits
        let limit = response_metadata_pair_fits(64, 512);
        assert(limit);
        let value = response_metadata_pair_fits(64, 513);
        assert(!value);

        let accepted = response_metadata_pair_fits(key_chars, value_chars);
        assert(accepted == (key_chars <= 64 && value_chars <= 512));
    }

    pub fn check_response_options(stream: bool, model: bool, store: bool) {
        let missing_stream = response_options(false, false, false);
        assert(missing_stream == Err(ResponseOptionRefusal::Stream)); // checks response_options_rule with check_response_options in responses_v1_rejects_stream_model_and_store_in_that_order
        let invalid_model = response_options(true, false, false);
        assert(invalid_model == Err(ResponseOptionRefusal::Model));
        let refusal = response_options(true, true, false);
        assert(refusal == Err(ResponseOptionRefusal::Store));
        let accepted = response_options(true, true, true);
        assert(accepted.is_ok());

        let result = response_options(stream, model, store);
        assert((result == Err(ResponseOptionRefusal::Stream)) == !stream);
        assert((result == Err(ResponseOptionRefusal::Model)) == (stream && !model));
        assert((result == Err(ResponseOptionRefusal::Store)) == (stream && model && !store));
    }

    pub fn check_indexed_text_source(ordinal: u64, completed: u64, open_message: bool) {
        let future = indexed_text_source(5, 4, true);
        assert(future.is_none()); // checks indexed_text_source_rule with check_indexed_text_source in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let finalized = indexed_text_source(3, 4, true);
        assert(finalized == Some(IndexedTextSource::Finalized(3)));
        let open = indexed_text_source(4, 4, true);
        assert(open == Some(IndexedTextSource::Open));
        let empty = indexed_text_source(4, 4, false);
        assert(empty.is_none());

        let result = indexed_text_source(ordinal, completed, open_message);
        assert((result == Some(IndexedTextSource::Finalized(ordinal))) == (ordinal < completed));
        assert((result == Some(IndexedTextSource::Open)) == (ordinal == completed && open_message));
    }

    pub fn check_frame_release_check(event_wake: bool, deadline_reached: bool, has_fragment: bool) {
        let expired = frame_release_check(true, true, true);
        assert(expired == ReleaseCheck::Expired); // checks release_check_rule with check_frame_release_check in authorization_deadline_preempts_a_long_fallback_and_buffered_batch
        let fragment = frame_release_check(false, true, true);
        assert(fragment == ReleaseCheck::Fragment);
        let durable = frame_release_check(true, false, false);
        assert(durable == ReleaseCheck::Durable);

        let result = frame_release_check(event_wake, deadline_reached, has_fragment);
        assert((result == ReleaseCheck::Expired) == (event_wake && deadline_reached));
        if let ReleaseCheck::Fragment = result {
            assert(has_fragment);
        }
    }

    pub fn check_fragment_release_check(recheck: bool, is_observing: bool, event_wake: bool) {
        let observing = fragment_release_check(false, true, true);
        assert(observing == FragmentCheck::CurrentHeader); // checks fragment_check_rule with check_fragment_release_check in runtime_race_gaps_stale_fragments_after_durable_catchup
        let fresh = fragment_release_check(true, false, false);
        assert(fresh == FragmentCheck::StoredHeader);
        let standing = fragment_release_check(false, false, true);
        assert(standing == FragmentCheck::Standing);

        let result = fragment_release_check(recheck, is_observing, event_wake);
        assert((result == FragmentCheck::Standing) == (!recheck && !is_observing));
        assert((result == FragmentCheck::CurrentHeader) == (event_wake && (recheck || is_observing)));
    }

    pub fn check_historical_model_name(provided: Option<&str>) {
        proof! {
            reveal_strlit("");
            reveal_strlit("named");
        }
        let absent = historical_model_name(None);
        assert(absent@ == "deployment-default"@); // checks model_name_rule with check_historical_model_name in explicit_runtime_default_is_not_confused_with_missing_legacy_evidence
        let blank = historical_model_name(Some(""));
        assert(blank@ == "deployment-default"@);
        let named = historical_model_name(Some("named"));
        assert(named@ == "named"@);

        let selected = historical_model_name(provided);
        proof! {
            if provided.is_some() && provided.unwrap()@.len() > 0 {
                assert(selected@ == provided.unwrap()@);
            } else {
                assert(selected@ == "deployment-default"@);
            }
        }
    }

    pub fn check_historical_model_step(initial: Option<&str>, turn: u64, known: bool, row: ModelRow<'_>) {
        let changed = historical_model_step(Some("initial"), 4, true, ModelRow::SettingsChanged);
        assert(changed == ModelStep::Continue { legacy_known: false }); // checks historical_model_rule with check_historical_model_step in historical_models_and_usage_stop_at_the_next_original_turn
        let legacy = historical_model_step(Some("initial"), 4, false, ModelRow::Turn { sequence: 4, turn_sequence: 4, model: None });
        assert(legacy == ModelStep::Found("unknown"));
        let wrong_sequence = historical_model_step(None, 4, true, ModelRow::Turn { sequence: 5, turn_sequence: 4, model: None });
        assert(wrong_sequence == ModelStep::Continue { legacy_known: true });

        let next = historical_model_step(initial, turn, known, row);
        if let ModelRow::SettingsChanged = row {
            assert(next == ModelStep::Continue { legacy_known: false });
        }
        if let ModelRow::Turn { sequence, turn_sequence, model } = row {
            if sequence != turn || turn_sequence != turn {
                assert(next == ModelStep::Continue { legacy_known: known });
            } else if model.is_none() && !known {
                assert(next == ModelStep::Found("unknown"));
            }
        }
    }

    pub fn check_historical_models(initial_model: Option<&str>, turn: u64, rows: &[ModelRow<'_>]) {
        let history = [
            ModelRow::SettingsChanged,
            ModelRow::Turn { sequence: 4, turn_sequence: 4, model: None },
            ModelRow::Turn { sequence: 4, turn_sequence: 4, model: Some("later") },
        ];
        assert(model_turn_matches(history@[1], 4));
        assert(!legacy_model_known(history@, 1));
        assert forall|i: int| #[trigger] first_model_turn(history@, 4, i) implies i == 1 by {
            if i == 2 { assert(model_turn_matches(history@[1], 4)); }
        }
        let name = historical_model_for_turn(Some("initial"), 4, &history);
        assert(name == Some("unknown")); // checks historical_models_rule with check_historical_models in historical_models_and_usage_stop_at_the_next_original_turn
        let initial = [ModelRow::Turn { sequence: 4, turn_sequence: 4, model: None }];
        proof! { reveal_strlit("initial"); }
        assert(legacy_model_known(initial@, 0));
        assert forall|i: int| #[trigger] first_model_turn(initial@, 4, i) implies i == 0 by {}
        let name = historical_model_for_turn(Some("initial"), 4, &initial);
        assert(name == Some("initial"));
        let missing = historical_model_for_turn(Some("initial"), 5, &initial);
        assert(missing.is_none());

        let result = historical_model_for_turn(initial_model, turn, rows);
        if result.is_none() {
            assert forall|i: int| 0 <= i < rows@.len() implies
                match #[trigger] rows@[i] {
                    ModelRow::Turn { sequence, turn_sequence, .. } => sequence != turn || turn_sequence != turn,
                    _ => true,
                } by { assert(!model_turn_matches(rows@[i], turn)); }
        }
    }

    pub fn check_response_nonblank(text: Option<&str>) {
        proof! {
            reveal_strlit("");
            reveal_strlit("a");
            assert(!"a"@[0].is_whitespace());
            assert(exists|i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace());
        }
        let absent = response_nonblank(None);
        assert(absent.is_none());
        let empty = response_nonblank(Some(""));
        assert(empty.is_none()); // checks response_nonblank_rule with check_response_nonblank in responses_v2_rejects_shapes_and_later_invalid_values
        let kept = response_nonblank(Some("a"));
        assert(kept == Some("a"));
        let observed = response_nonblank(text);
        if let Some(original) = observed {
            assert(text == Some(original));
            assert(exists|i: int| 0 <= i < original@.len() && !(#[trigger] original@[i]).is_whitespace());
        } else if let Some(original) = text {
            assert(forall|i: int| 0 <= i < original@.len() ==> (#[trigger] original@[i]).is_whitespace());
        }
    }

    pub fn check_conversation_shape() {
        proof! {
            reveal_strlit("agent");
            assert(!"agent"@[0].is_whitespace());
            assert(exists|i: int| 0 <= i < "agent"@.len() && !(#[trigger] "agent"@[i]).is_whitespace());
        }
        let too_many = conversation_id(DecodedConversation::Object {fields: 2, id: Some("agent")});
        assert(too_many.is_none()); // checks conversation_shape_rule with check_conversation_shape in responses_v2_rejects_shapes_and_later_invalid_values
        let no_string = conversation_id(DecodedConversation::Object {fields: 1, id: None});
        assert(no_string.is_none());
        let exact = conversation_id(DecodedConversation::Object {fields: 1, id: Some("agent")});
        assert(exact == Some("agent"));
    }

    pub fn check_response_field_coverage() {
        proof! {
            reveal_strlit("input"); reveal_strlit("unknown"); reveal_strlit("extra");
            reveal_strlit("conversation"); reveal_strlit("previous_response_id");
            reveal_strlit("stream"); reveal_strlit("metadata"); reveal_strlit("event_context");
            reveal_strlit("answer_context"); reveal_strlit("after_turn_sequence");
            reveal_strlit("task_acceptance"); reveal_strlit("model"); reveal_strlit("store");
        }
        let unsupported = ["input", "unknown", "extra"];
        let bad = first_unsupported_response_field(&unsupported);
        assert(unsupported@[0] == "input" && unsupported@[1] == "unknown" && unsupported@[2] == "extra");
        assert(bad == Some(1)); // checks first_response_field_rule with check_response_field_coverage in responses_v2_rejects_shapes_and_later_invalid_values
        let accepted = ["input", "stream"];
        let allowed = first_unsupported_response_field(&accepted);
        assert(accepted@[0] == "input" && accepted@[1] == "stream");
        assert(allowed.is_none());
    }

    pub fn check_response_metadata_coverage(pairs: &[(usize, usize)]) {
        let invalid = [(64usize, 512usize), (1usize, 513usize)];
        let bad = response_metadata_fits(&invalid);
        assert(invalid@[1].1 == 513);
        assert(!bad); // checks response_metadata_rule with check_response_metadata_coverage in responses_v2_rejects_shapes_and_later_invalid_values
        let valid = [(64usize, 512usize), (1usize, 2usize)];
        let allowed = response_metadata_fits(&valid);
        assert(valid@[0] == (64usize, 512usize) && valid@[1] == (1usize, 2usize));
        assert forall|i: int| 0 <= i < valid@.len() implies
            (#[trigger] valid@[i]).0 <= 64 && valid@[i].1 <= 512 by {
                if i == 0 { assert(valid@[i] == valid@[0]); }
                else { assert(valid@[i] == valid@[1]); }
            }
        assert(allowed);
        let accepted = response_metadata_fits(pairs);
        if accepted {
            assert(pairs@.len() <= 16);
            assert forall|i: int| 0 <= i < pairs@.len() implies
                (#[trigger] pairs@[i]).0 <= 64 && pairs@[i].1 <= 512 by {};
        }
    }

    pub fn check_response_create_plan() {
        proof! {
            reveal_strlit("agent");
            reveal_strlit("model");
            assert(!"model"@[0].is_whitespace());
            assert(exists|i: int| 0 <= i < "model"@.len() && !(#[trigger] "model"@[i]).is_whitespace());
        }
        let fields = [];
        let missing_stream = response_create_plan(DecodedResponseOptions {
            fields: &fields, has_previous_response: false, path_agent: Some("agent"),
            conversation: None, stream: None, model: Some(None), store: Some(Some(false)),
        });
        assert(matches!(missing_stream, Err(ResponseCreateRefusal::Stream))); // checks response_create_plan_rule with check_response_create_plan in responses_v2_rejects_shapes_and_later_invalid_values
        let invalid_model = response_create_plan(DecodedResponseOptions {
            fields: &fields, has_previous_response: false, path_agent: Some("agent"),
            conversation: None, stream: Some(Some(true)), model: Some(None), store: Some(Some(false)),
        });
        assert(matches!(invalid_model, Err(ResponseCreateRefusal::Model)));
        let valid = response_create_plan(DecodedResponseOptions {
            fields: &fields, has_previous_response: false, path_agent: Some("agent"),
            conversation: None, stream: Some(Some(true)), model: Some(Some("model")), store: None,
        });
        assert(match valid {
            Ok(plan) => plan.agent == "agent" && plan.model == Some("model"),
            Err(_) => false,
        });
    }

    pub fn check_response_text_coverage() {
        proof! { reveal_strlit("user"); reveal_strlit("input_text"); }
        let first = DecodedInputPart { fields: 2, kind: Some("input_text"), text: Some("one") };
        let second = DecodedInputPart { fields: 2, kind: Some("input_text"), text: Some("two") };
        let invalid = DecodedInputPart { fields: 2, kind: Some("input_text"), text: None };
        let parts = [first, invalid];
        let message = DecodedInputMessage { fields: 2, role: Some("user"), kind: None,
            content: DecodedMessageText::Parts(&parts) };
        let bad = response_text_parts(DecodedResponseInput::Messages { count: 1, first: Some(message) });
        assert(parts@[1] == invalid);
        assert(bad.is_none()); // checks response_text_parts_rule with check_response_text_coverage in responses_v2_rejects_shapes_and_later_invalid_values
        let accepted_parts = [first, second];
        let accepted = DecodedInputMessage { fields: 2, role: Some("user"), kind: None,
            content: DecodedMessageText::Parts(&accepted_parts) };
        let exact = response_text_parts(DecodedResponseInput::Messages { count: 1, first: Some(accepted) });
        assert(accepted_parts@[0] == first && accepted_parts@[1] == second);
        assert forall|i: int| 0 <= i < accepted_parts@.len() implies {
            let part = #[trigger] accepted_parts@[i];
            part.fields == 2 && part.kind == Some("input_text") && part.text.is_some()
        } by {
            if i == 0 { assert(accepted_parts@[i] == first); }
            else { assert(accepted_parts@[i] == second); }
        }
        assert(exact.is_some());
        assert(exact.unwrap()@[0] == "one" && exact.unwrap()@[1] == "two");
        assert(exact.unwrap()@ =~= seq!["one", "two"]);
        let many = response_text_parts(DecodedResponseInput::Messages { count: 2, first: Some(accepted) });
        assert(many.is_none());
    }

    pub fn check_items_field() {
        proof! {
            reveal_strlit("after"); reveal_strlit("before"); reveal_strlit("limit");
            reveal_strlit("order"); reveal_strlit("cursor");
        }
        let before = items_field("before");
        assert(before); // checks items_field_rule with check_items_field in before_returns_the_nearest_preceding_items_in_traversal_order
        let unknown = items_field("cursor");
        assert(!unknown);
    }

    pub fn check_items_query() {
        proof! {
            reveal_strlit("asc");
            reveal_strlit("desc");
            reveal_strlit("other");
        }
        let default = items_query(None, None, None, None);
        assert(default == Ok(ItemsQuery { limit: 20, ascending: false, cursor: ItemsCursor::Initial })); // checks items_query_rule with check_items_query in before_returns_the_nearest_preceding_items_in_traversal_order
        let accepted = items_query(Some(Some(100)), Some("asc"), None, Some("id"));
        assert(accepted == Ok(ItemsQuery { limit: 100, ascending: true, cursor: ItemsCursor::Before("id") }));
        let bad_limit = items_query(Some(Some(101)), Some("other"), Some("a"), Some("b"));
        assert(bad_limit == Err(ItemsQueryError::Limit));
        let bad_order = items_query(None, Some("other"), Some("a"), Some("b"));
        assert(bad_order == Err(ItemsQueryError::Order));
        let both = items_query(None, Some("desc"), Some("a"), Some("b"));
        assert(both == Err(ItemsQueryError::BothCursors));
    }

    pub fn check_item_position() {
        proof! { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("missing"); }
        let ids = ["a", "b", "b"];
        let found = item_position(&ids, "b");
        assert(ids@[0]@ != "b"@ && ids@[1]@ == "b"@);
        assert(found is Some);
        assert(found->Some_0 <= 1);
        assert(found == Some(1)); // checks item_position_rule with check_item_position in before_returns_the_nearest_preceding_items_in_traversal_order
        let missing = item_position(&ids, "missing");
        assert(missing.is_none());
    }

    pub fn check_items_page() {
        proof! {
            reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("c");
            reveal_strlit("d"); reveal_strlit("e"); reveal_strlit("f");
            reveal_strlit("missing");
        }
        let ids = ["a", "b", "c", "d", "e", "f"];
        let query = ItemsQuery { limit: 2, ascending: true, cursor: ItemsCursor::Before("f") };
        let before = items_page(&ids, query);
        assert(ids@[5]@ == "f"@);
        assert(before is Ok);
        let ghost page = before->Ok_0;
        assert(page.start + page.count < 6);
        assert forall|i: int| 0 <= i < 5 implies #[trigger] ids@[i]@ != "f"@ by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4);
        }
        assert(page.start + page.count == 5);
        assert(before == Ok(ItemsPage { start: 3, count: 2, has_more: true })); // checks items_page_rule with check_items_page in before_returns_the_nearest_preceding_items_in_traversal_order
        let empty = items_page(&ids, ItemsQuery { limit: 2, ascending: true, cursor: ItemsCursor::Before("a") });
        assert(ids@[0]@ == "a"@);
        assert(empty == Ok(ItemsPage { start: 0, count: 0, has_more: false }));
        let after = items_page(&ids, ItemsQuery { limit: 2, ascending: true, cursor: ItemsCursor::After("b") });
        assert(ids@[0]@ != "b"@ && ids@[1]@ == "b"@);
        assert(after == Ok(ItemsPage { start: 2, count: 2, has_more: true }));
        let missing = items_page(&ids, ItemsQuery { limit: 2, ascending: true, cursor: ItemsCursor::Before("missing") });
        assert forall|i: int| 0 <= i < 6 implies #[trigger] ids@[i]@ != "missing"@ by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5);
        }
        assert(missing == Err(MissingItemCursor::Before));
    }

    pub fn check_live_disposition() {
        proof! { reveal_strlit("a"); reveal_strlit("b"); }
        let header = LiveHeader { agent: "a", generation: Some(3), turn: Some(4), head: 12, committed: 8 };
        let source = LiveSource { agent: "a", generation: 3, turn: 4, after: 13, kind: LiveKind::Message };
        let future = live_disposition(header, source, true);
        assert(future == LiveDisposition::Hold); // checks live_disposition_rule with check_live_disposition in agent_stream_releases_only_current_fragments
        let foreign = live_disposition(header, LiveSource { agent: "b", ..source }, true);
        assert(foreign == LiveDisposition::Ignore);
        let old = live_disposition(header, LiveSource { generation: 2, after: 12, ..source }, true);
        assert(old == LiveDisposition::Gap);
        let current = live_disposition(header, LiveSource { after: 8, ..source }, false);
        assert(current == LiveDisposition::Queue);
    }

    pub fn check_current_live() {
        let header = LiveHeader { agent: "a", generation: Some(3), turn: Some(4), head: 12, committed: 8 };
        let source = LiveSource { agent: "a", generation: 3, turn: 4, after: 8, kind: LiveKind::Message };
        let current = current_live(header, source);
        assert(current); // checks current_live_rule with check_current_live in agent_stream_releases_only_current_fragments
        let old = current_live(header, LiveSource { after: 7, ..source });
        assert(!old);
        let thought = current_live(header, LiveSource { kind: LiveKind::Thought, after: 7, ..source });
        assert(thought);
    }

    pub fn check_deferred_live() {
        let header = LiveHeader { agent: "a", generation: Some(3), turn: Some(4), head: 12, committed: 8 };
        let source = LiveSource { agent: "a", generation: 3, turn: 4, after: 8, kind: LiveKind::Message };
        let obsolete = deferred_live(header, source, false);
        assert(obsolete == DeferredFragment::Gap); // checks deferred_live_rule with check_deferred_live in agent_stream_releases_only_current_fragments
        let current = deferred_live(header, source, true);
        assert(current == DeferredFragment::Keep);
        let newer = deferred_live(header, LiveSource { after: 13, ..source }, true);
        assert(newer == DeferredFragment::Drop);
    }

    pub fn check_stream_owner() {
        let token = StreamOwner { agent: "a", instance: "one", epoch: 3, protocol: 2 };
        let changed = stream_owner_matches(token, StreamOwner { epoch: 4, ..token });
        assert(!changed); // checks stream_owner_rule with check_stream_owner in agent_stream_rejects_stale_attachment_and_expiry
        let exact = stream_owner_matches(token, token);
        assert(exact);
    }

    pub fn check_stream_head() {
        let head = StreamHead { agent: "a", created: "t", generation: Some(3), turn: None, head: 5 };
        let changed = stream_head_matches(head, StreamHead { head: 6, ..head });
        assert(!changed); // checks stream_head_rule with check_stream_head in agent_stream_rejects_stale_attachment_and_expiry
        let exact = stream_head_matches(head, head);
        assert(exact);
    }

    pub fn check_reattach() {
        let owner = StreamOwner { agent: "a", instance: "one", epoch: 3, protocol: 2 };
        let head = StreamHead { agent: "a", created: "t", generation: Some(3), turn: None, head: 5 };
        let facts = ReattachFacts { after: 5, current: head, drained: Some((owner, head)),
            interrupted: owner, held: false, deferred: 0, discarded: 0 };
        let ready = reattach_step(facts, Ordering::Less);
        assert(ready == ReattachStep::Subscribe); // checks reattach_rule with check_reattach in agent_stream_rejects_stale_attachment_and_expiry
        let late = reattach_step(facts, Ordering::Equal);
        assert(late == ReattachStep::Expired);
        let held = reattach_step(ReattachFacts { held: true, ..facts }, Ordering::Less);
        assert(held == ReattachStep::Ineligible);
    }

    pub fn check_live_interruption() {
        let batch = live_interruption(true);
        assert(batch == LiveInterruption::CatchUp); // checks live_interruption_rule with check_live_interruption in agent_stream_rejects_stale_attachment_and_expiry
        let idle = live_interruption(false);
        assert(idle == LiveInterruption::Reattach);
    }

    pub fn check_drained_owner() {
        let owner = StreamOwner { agent: "a", instance: "one", epoch: 3, protocol: 2 };
        let retained = capture_drained_owner(owner, Some(owner), Some(owner));
        assert(!retained); // checks drained_owner_rule with check_drained_owner in agent_stream_rejects_stale_attachment_and_expiry
        let initial = capture_drained_owner(owner, None, Some(owner));
        assert(initial);
        let detached = capture_drained_owner(owner, None, None);
        assert(!detached);
    }

    pub fn check_live_tail() {
        let caught = live_tail_ready(true, 8, 8);
        assert(caught); // checks live_tail_rule with check_live_tail in agent_stream_catchup_precedes_live_queue
        let delayed = live_tail_ready(true, 7, 8);
        assert(!delayed);
        let bounded = live_tail_ready(false, 8, 8);
        assert(!bounded);
    }

    pub fn check_wait_for_live() {
        let ready = wait_for_live(false, 0, 0, Some(8), 8);
        assert(!ready); // checks wait_for_live_rule with check_wait_for_live in agent_stream_catchup_precedes_live_queue
        let future = wait_for_live(false, 0, 0, Some(9), 8);
        assert(future);
        let lost = wait_for_live(false, 1, 0, None, 8);
        assert(!lost);
    }

    pub fn check_refresh_tail() {
        let head = StreamHead { agent: "a", created: "t", generation: Some(3), turn: None, head: 5 };
        let delayed = refresh_tail_required(head, head, 4);
        assert(delayed); // checks refresh_tail_rule with check_refresh_tail in agent_stream_catchup_precedes_live_queue
        let idle = refresh_tail_required(head, head, 5);
        assert(!idle);
        let changed = refresh_tail_required(head, StreamHead { generation: Some(4), ..head }, 5);
        assert(changed);
    }

    pub fn check_stream_opening() {
        let bounded = stream_opening(false, true, true);
        assert(!bounded.live && !bounded.heads && bounded.bounded && !bounded.gap); // checks stream_opening_rule with check_stream_opening in agent_stream_catchup_precedes_live_queue
        let following = stream_opening(true, false, true);
        assert(following.live && following.heads && !following.bounded && following.gap);
    }

    pub fn check_stream_bound() {
        let bounded = stream_read_bound(true, 3);
        assert(bounded == Some(3)); // checks stream_bound_rule with check_stream_bound in agent_stream_catchup_precedes_live_queue
        let following = stream_read_bound(false, 3);
        assert(following.is_none());
    }

    pub fn check_stream_end() {
        let complete = stream_ended(false, 3, 3);
        assert(complete); // checks stream_end_rule with check_stream_end in agent_stream_catchup_precedes_live_queue
        let live = stream_ended(true, 3, 3);
        assert(!live);
        let delayed = stream_ended(false, 2, 3);
        assert(!delayed);
    }

    pub fn check_stream_payload() {
        let boundary = stream_payload_fits(64, 64);
        assert(boundary); // checks stream_payload_rule with check_stream_payload in agent_stream_catchup_precedes_live_queue
        let excess = stream_payload_fits(65, 64);
        assert(!excess);
    }

    pub fn check_live_batch() {
        let pending = live_batch_validation(false, 1);
        assert(pending); // checks live_batch_rule with check_live_batch in agent_stream_catchup_precedes_live_queue
        let empty = live_batch_validation(false, 0);
        assert(!empty);
        let previous = live_batch_validation(true, 0);
        assert(previous);
    }

    pub fn check_release_authorized() {
        let allowed = release_authorized::<u16>(Some(Ok(())));
        assert(allowed); // checks release_authorized_rule with check_release_authorized in agent_stream_releases_only_current_fragments
        let refused = release_authorized::<u16>(Some(Err(403)));
        assert(!refused);
        let missing = release_authorized::<u16>(None);
        assert(!missing);
    }

    pub fn check_discovery_step() {
        proof! { reveal_strlit("RUN_ERROR"); reveal_strlit("RUN_FINISHED"); }
        let match_row = discovery_step(9, Some(9), "RUN_ERROR");
        assert(match_row == DiscoveryStep::Attach); // checks discovery_step_rule with check_discovery_step in agui_discovery_is_confined_to_the_current_error_suffix
        let adjacent = discovery_step(9, Some(8), "RUN_ERROR");
        assert(adjacent == DiscoveryStep::Stop);
        let finish = discovery_step(9, Some(9), "RUN_FINISHED");
        assert(finish == DiscoveryStep::Skip);
        let unnumbered = discovery_step(9, None, "RUN_ERROR");
        assert(unnumbered == DiscoveryStep::Stop);
    }

    pub fn check_current_run() {
        let current = current_run(false, Some(3), Some(3));
        assert(current); // checks current_run_rule with check_current_run in agui_replay_never_enters_another_turn
        let ended = current_run(true, Some(3), Some(3));
        assert(!ended);
        let idle = current_run(false, None, None);
        assert(!idle);
        let other = current_run(false, Some(3), Some(4));
        assert(!other);
    }

    pub fn check_replay_queue_step() {
        let text = replay_queue_step(true, 0, true, 1);
        assert(text == ReplayQueueStep::ContinueText); // checks replay_queue_step_rule with check_replay_queue_step in agui_replay_keeps_unicode_text_before_the_next_turn
        let pending = replay_queue_step(true, 1, true, 1);
        assert(pending == ReplayQueueStep::Wait);
        let next = replay_queue_step(true, 0, false, 1);
        assert(next == ReplayQueueStep::Read);
        let empty = replay_queue_step(true, 0, false, 0);
        assert(empty == ReplayQueueStep::Empty);
    }

    pub fn check_agui_fragment() {
        let header = LiveHeader { agent: "a", generation: Some(3), turn: Some(4), head: 12, committed: 8 };
        let source = LiveSource { agent: "a", generation: 3, turn: 4, after: 13, kind: LiveKind::Message };
        let other_turn = agui_fragment(header, LiveSource { turn: 5, ..source });
        assert(other_turn == AguiFragment::Ignore); // checks agui_fragment_rule with check_agui_fragment in agui_replay_never_enters_another_turn
        let expected = agui_fragment(header, source);
        assert(expected == AguiFragment::Hold);
        let current = agui_fragment(header, LiveSource { after: 12, ..source });
        assert(current == AguiFragment::Publish);
    }

    pub fn check_agui_row() {
        let next = agui_row(5, 6, Some(3), 3, Some(6));
        assert(next == AguiRow::End); // checks agui_row_rule with check_agui_row in agui_replay_never_enters_another_turn
        let repeated = agui_row(6, 6, Some(3), 3, Some(6));
        assert(repeated == AguiRow::Skip);
        let stream = agui_row(5, 6, None, 3, Some(6));
        assert(stream == AguiRow::Project(6));
    }

    pub fn check_text_step() {
        let data = [b'a'; 8193];
        let bytes: &[u8] = &data;
        let partial = text_step(1, bytes, 0);
        assert(bytes@.len() == 8193);
        assert(bytes@[8192] == b'a');
        assert(partial is Delta);
        assert(match partial {
            TextStep::Delta { end, .. } => end == 8192,
            _ => false,
        });
        assert(partial == TextStep::Delta { end: 8192, complete: false }); // checks text_step_rule with check_text_step in agui_replay_keeps_unicode_text_before_the_next_turn
        let initial = text_step(0, &[], 0);
        assert(initial == TextStep::Start);
        let empty = text_step(1, &[], 0);
        assert(empty == TextStep::Delta { end: 0, complete: true });
        let end = text_step(2, &[], 0);
        assert(end == TextStep::Finish);
    }

    pub fn check_agui_opening() {
        let resume = agui_opening(true, Some(3));
        assert(resume == AguiOpening::ResourceRun(3)); // checks agui_opening_rule with check_agui_opening in agui_replay_never_enters_another_turn
        let owner_run = agui_opening(false, Some(3));
        assert(owner_run == AguiOpening::OwnerRun(3));
        let owner = agui_opening(false, None);
        assert(owner == AguiOpening::Owner);
        let resource = agui_opening(true, None);
        assert(resource == AguiOpening::Resource);
    }

    pub fn check_agui_header() {
        reveal_with_fuel(decimal_value, 4);
        let cursor = [b'5'];
        assert(cursor@ == seq![53u8]);
        let query = Some((3, Some(3)));
        let repeated = agui_header(query, Some(&cursor), Some(&cursor));
        assert(repeated.is_none()); // checks agui_header_rule with check_agui_header in agui_refuses_conflicting_replay_positions
        let resumed = agui_header(query, Some(&cursor), None);
        assert(resumed == Some((5, Some(3))));
        let invalid = agui_header(None, Some(&cursor), None);
        assert(invalid.is_none());
        let no_header = agui_header(query, None, None);
        assert(no_header == query);
    }

    pub fn check_agui_refusal() {
        let cursor = agui_refusal(AguiFailure::InvalidPage, true, 7, Some(6));
        assert(cursor == AguiRefusal::BeyondHead(6)); // checks agui_refusal_rule with check_agui_refusal in agui_replay_never_enters_another_turn
        let same = agui_refusal(AguiFailure::InvalidPage, true, 6, Some(6));
        assert(same == AguiRefusal::Read);
        let resume = agui_refusal(AguiFailure::UnknownRun, true, 7, Some(6));
        assert(resume == AguiRefusal::TurnNotFound);
        let submit = agui_refusal(AguiFailure::UnknownRun, false, 7, Some(6));
        assert(submit == AguiRefusal::Unavailable);
    }

    pub fn check_agui_source() {
        let seen = agui_source(7, 7);
        assert(!seen); // checks agui_source_rule with check_agui_source in agui_replay_never_enters_another_turn
        let later = agui_source(7, 8);
        assert(later);
        let earlier = agui_source(7, 6);
        assert(!earlier);
    }

    pub fn check_agui_close() {
        let closed = agui_close(Some(3), true);
        assert(closed); // checks agui_close_rule with check_agui_close in agui_replay_never_enters_another_turn
        let unscoped = agui_close(None, true);
        assert(!unscoped);
        let other = agui_close(Some(3), false);
        assert(!other);
    }

    pub fn check_agui_budget() {
        let exact = agui_budget(200, 4194304);
        assert(exact); // checks agui_budget_rule with check_agui_budget in agui_replay_keeps_unicode_text_before_the_next_turn
        let frames = agui_budget(201, 4194304);
        assert(!frames);
        let bytes = agui_budget(200, 4194305);
        assert(!bytes);
    }

    pub fn check_agui_drain() {
        let partial = agui_drain(0, true, Some(6), 6);
        assert(!partial); // checks agui_drain_rule with check_agui_drain in agui_replay_keeps_unicode_text_before_the_next_turn
        let complete = agui_drain(0, false, Some(6), 6);
        assert(complete);
        let queued = agui_drain(1, false, Some(6), 6);
        assert(!queued);
        let live = agui_drain(0, false, None, 6);
        assert(!live);
    }

    pub fn check_agui_interrupt() {
        let same = agui_interrupt(6, Some(6));
        assert(same); // checks agui_interrupt_rule with check_agui_interrupt in agui_replay_never_enters_another_turn
        let missing = agui_interrupt(6, None);
        assert(!missing);
        let prior = agui_interrupt(6, Some(5));
        assert(!prior);
    }

    pub fn check_agui_live() {
        let after_end = agui_live(true, true);
        assert(!after_end); // checks agui_live_rule with check_agui_live in agui_replay_never_enters_another_turn
        let bounded = agui_live(false, false);
        assert(!bounded);
        let live = agui_live(false, true);
        assert(live);
    }

    pub fn check_agui_text_role() {
        let user = agui_text_role(AguiTextRole::User);
        assert(user is Some && user->Some_0@ == "user"@); // checks agui_text_role_rule with check_agui_text_role in agui_replay_keeps_unicode_text_before_the_next_turn
        let assistant = agui_text_role(AguiTextRole::Assistant);
        assert(assistant is Some && assistant->Some_0@ == "assistant"@);
        let other = agui_text_role(AguiTextRole::Other);
        assert(other.is_none());
    }

    pub fn check_agui_path() {
        let legacy = agui_path(false, Some(3));
        assert(legacy == AguiPath::Legacy); // checks agui_path_rule with check_agui_path in agui_replay_never_enters_another_turn
        let bounded = agui_path(true, None);
        assert(bounded == AguiPath::Bounded);
        let submitted = agui_path(true, Some(3));
        assert(submitted == AguiPath::Submitted(3));
    }

    pub fn check_agui_grant() {
        let missing = agui_grant::<u64>(true, None);
        assert(missing == AguiGrant::Request); // checks agui_grant_rule with check_agui_grant in agui_replay_never_enters_another_turn
        let grant = 3u64;
        let matched = agui_grant(true, Some(&grant));
        assert(matched == AguiGrant::Reuse);
        let owner = agui_grant::<u64>(false, None);
        assert(owner == AguiGrant::Owner);
    }

    pub fn check_agui_follow() {
        let default = agui_follow(None);
        assert(default); // checks agui_follow_rule with check_agui_follow in agui_replay_never_enters_another_turn
        let bounded = agui_follow(Some(false));
        assert(!bounded);
        let live = agui_follow(Some(true));
        assert(live);
    }

    pub fn check_agui_turn() {
        let mismatch = agui_turn(Some(3), 3, Some(6));
        assert(mismatch.is_none()); // checks agui_turn_rule with check_agui_turn in agui_replay_never_enters_another_turn
        let resumed = agui_turn(Some(3), 3, Some(3));
        assert(resumed == Some(3));
        let continued = agui_turn(None, 3, Some(6));
        assert(continued == Some(6));
        let message = agui_turn(Some(3), 3, None);
        assert(message == Some(3));
    }

    pub fn check_agui_refresh() {
        let previous = StreamHead { agent: "a", created: "i", generation: Some(1), turn: Some(3), head: 6 };
        let shrunk = agui_refresh(Some(previous), StreamHead { head: 5, ..previous }, 5);
        assert(shrunk == AguiRefresh::Lost); // checks agui_refresh_rule with check_agui_refresh in agui_replay_refresh_checks_the_original_head
        let queued = agui_refresh(Some(previous), previous, 5);
        assert(queued == AguiRefresh::CatchUp);
        let idle = agui_refresh(Some(previous), previous, 6);
        assert(idle == AguiRefresh::Current);
        let changed = agui_refresh(Some(previous), StreamHead { generation: Some(2), ..previous }, 6);
        assert(changed == AguiRefresh::CatchUp);
    }

    pub fn check_agui_page_scope() {
        let bounded = agui_page_scope(false, false);
        assert(bounded); // checks agui_page_scope_rule with check_agui_page_scope in agui_replay_checks_the_selected_run_boundary
        let observing = agui_page_scope(false, true);
        assert(!observing);
        let live = agui_page_scope(true, false);
        assert(!live);
    }

    pub fn check_agui_incarnation() {
        proof! { reveal_strlit("i"); reveal_strlit("j"); }
        let accepted = agui_incarnation(Some("i"), "i");
        assert(accepted); // checks agui_incarnation_rule with check_agui_incarnation in agui_replay_refresh_checks_the_original_head
        let changed = agui_incarnation(Some("i"), "j");
        assert(!changed);
        let missing = agui_incarnation(None, "i");
        assert(!missing);
    }

    pub fn check_agui_initial_read() {
        let above = agui_initial_read(7, Some(8), 6, false);
        assert(above == AguiInitialRead::BeyondHead); // checks agui_initial_read_rule with check_agui_initial_read in agui_replay_checks_the_selected_run_boundary
        let absent = agui_initial_read(6, Some(8), 6, false);
        assert(absent == AguiInitialRead::MissingRun);
        let seek = agui_initial_read(1, Some(3), 6, false);
        assert(seek == AguiInitialRead::Seek { prefix: 2, through: Some(6) });
        let live = agui_initial_read(4, Some(3), 6, true);
        assert(live == AguiInitialRead::Seek { prefix: 4, through: None });
    }

    pub fn check_agui_turn_start() {
        let mismatch = agui_turn_start(Some(3), 4, Some(3));
        assert(!mismatch); // checks agui_turn_start_rule with check_agui_turn_start in agui_replay_checks_the_selected_run_boundary
        let exact = agui_turn_start(Some(3), 3, Some(3));
        assert(exact);
        let other = agui_turn_start(Some(3), 3, Some(4));
        assert(!other);
    }

    pub fn check_agui_resume_turn() {
        let completed = agui_resume_turn(3, 6, true, true, Some(6), Some(6), None, 0);
        assert(completed == AguiResume::Terminal); // checks agui_resume_turn_rule with check_agui_resume_turn in agui_replay_checks_the_selected_run_boundary
        let beyond = agui_resume_turn(3, 7, true, true, Some(6), Some(7), None, 0);
        assert(beyond == AguiResume::InvalidPage);
        let missing = agui_resume_turn(3, 6, false, true, Some(6), Some(6), None, 0);
        assert(missing == AguiResume::Unknown);
        let pending = agui_resume_turn(3, 6, true, true, None, Some(6), Some(3), 1);
        assert(pending == AguiResume::Pending);
        let other = agui_resume_turn(3, 6, true, true, None, Some(6), Some(7), 1);
        assert(other == AguiResume::Continue);
        let submitted = agui_resume_turn(3, 6, true, false, Some(6), Some(6), None, 0);
        assert(submitted == AguiResume::Submitted);
    }

    pub fn check_agui_validation() {
        let expired = agui_validation(Some(true), Some(false), Some(0), true);
        assert(expired == AguiValidation::Expired); // checks agui_validation_rule with check_agui_validation in agui_replay_refresh_checks_the_original_head
        let ended = agui_validation(Some(false), Some(false), Some(0), true);
        assert(ended == AguiValidation::CustodyEnded);
        let fresh = agui_validation(Some(true), Some(true), Some(1), true);
        assert(fresh == AguiValidation::Fresh);
        let personal = agui_validation(None, Some(true), Some(1), true);
        assert(personal == AguiValidation::Cached);
    }

    pub fn check_agui_cache() {
        let expired = agui_cache(false, 1_000_000_000, true);
        assert(!expired); // checks agui_cache_rule with check_agui_cache in agui_replay_refresh_checks_the_original_head
        let cached = agui_cache(false, 999_999_999, true);
        assert(cached);
        let forced = agui_cache(true, 999_999_999, true);
        assert(!forced);
    }

    pub fn check_agui_terminal() {
        let other = agui_terminal(Some(3), 3, true, None, AguiEnd::Completed(7));
        assert(!other); // checks agui_terminal_rule with check_agui_terminal in agui_replay_checks_the_selected_run_boundary
        let stopped = agui_terminal(Some(3), 3, true, None, AguiEnd::Stopped);
        assert(stopped);
        let earlier = agui_terminal(Some(3), 3, true, Some(6), AguiEnd::Deleted);
        assert(!earlier);
    }

    pub fn check_agui_missing() {
        let missing = agui_missing(Some(3), 2, 3, false);
        assert(missing); // checks agui_missing_rule with check_agui_missing in agui_replay_checks_the_selected_run_boundary
        let skipped = agui_missing(Some(3), 2, 2, false);
        assert(!skipped);
        let found = agui_missing(Some(3), 2, 3, true);
        assert(!found);
    }

    pub fn check_agui_submit() {
        let started = agui_submit(Some(3), 3);
        assert(started); // checks agui_submit_rule with check_agui_submit in agui_replay_checks_the_selected_run_boundary
        let waiting = agui_submit(Some(3), 2);
        assert(!waiting);
        let all = agui_submit(None, 3);
        assert(!all);
    }

    pub fn check_agui_release() {
        let original = StreamHead { agent: "a", created: "i", generation: Some(1), turn: Some(3), head: 6 };
        let current = StreamHead { head: 7, ..original };
        let stale = agui_release(true, Some(original), Some(current), "REASONING_MESSAGE_CONTENT", false);
        assert(stale == AguiRelease::LoseBatch); // checks agui_release_rule with check_agui_release in agui_replay_refresh_checks_the_original_head
        let foreign = agui_release(false, Some(original), Some(current), "REASONING_MESSAGE_CONTENT", false);
        assert(foreign == AguiRelease::Suppress);
        let owner = agui_release(false, Some(original), Some(current), "REASONING_MESSAGE_CONTENT", true);
        assert(owner == AguiRelease::Deliver);
    }

    pub fn check_agui_waiting() {
        let current = agui_waiting(false, Some(3), Some(3), true);
        assert(current); // checks agui_waiting_rule with check_agui_waiting in agui_replay_checks_the_selected_run_boundary
        let exhausted = agui_waiting(true, Some(3), Some(3), true);
        assert(!exhausted);
        let other = agui_waiting(false, Some(3), Some(7), true);
        assert(!other);
    }

    pub fn check_launch_standing() {
        let erasing = launch_standing(Some(true));
        assert(erasing == LaunchStanding::Erasing); // checks launch_standing_rule with check_launch_standing in agui_launch_replay_checks_standing_before_delivery
        let available = launch_standing(Some(false));
        assert(available == LaunchStanding::Admit);
        let missing = launch_standing(None);
        assert(missing == LaunchStanding::Unavailable);
    }

    pub fn check_launch_poll() {
        let buffered = launch_poll(1, false, 1, 1);
        assert(buffered == LaunchPoll::Deliver); // checks launch_poll_rule with check_launch_poll in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let finite = launch_poll(0, false, 1, 1);
        assert(finite == LaunchPoll::Stop);
        let full = launch_poll(0, true, 1, 1);
        assert(full == LaunchPoll::Read);
        let partial = launch_poll(0, true, 1, 2);
        assert(partial == LaunchPoll::Wait);
    }

    pub fn check_launch_head() {
        let exact = launch_head(7, 7);
        assert(exact); // checks launch_head_rule with check_launch_head in agui_launch_replay_checks_standing_before_delivery
        let later = launch_head(8, 7);
        assert(!later);
    }

    pub fn check_launch_options() {
        let defaults = launch_options(None, None, 50);
        assert(defaults == (50, true)); // checks launch_options_rule with check_launch_options in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let selected = launch_options(Some(3), Some(false), 50);
        assert(selected == (3, false));
    }

    pub fn check_launch_header() {
        let cursor = [b'1'];
        reveal_with_fuel(decimal_value, 3);
        assert(cursor@ == seq![49u8]);
        let repeated = launch_header(Some(&cursor), Some(&cursor));
        assert(repeated.is_err()); // checks launch_header_rule with check_launch_header in agui_launch_replay_checks_standing_before_delivery
        let absent = launch_header(None, None);
        assert(absent == Ok(None));
        let single = launch_header(Some(&cursor), None);
        assert(single == Ok(Some(1)));
    }

    pub fn check_launch_problem() {
        let head = launch_problem(LaunchProblem::BeyondHead(7));
        assert(head == (400, Some(7))); // checks launch_problem_rule with check_launch_problem in agui_launch_replay_checks_standing_before_delivery
        let hidden = launch_problem(LaunchProblem::Missing);
        assert(hidden == (404, None));
        let erased = launch_problem(LaunchProblem::Erasing);
        assert(erased == (403, None));
    }

    pub fn check_companion_paused() {
        let pausing = companion_paused(CompanionSandboxStatus::Pausing);
        assert(pausing); // checks companion_paused_rule with check_companion_paused in agui_sandbox_reports_the_current_lineage
        let paused = companion_paused(CompanionSandboxStatus::Paused);
        assert(paused);
        let active = companion_paused(CompanionSandboxStatus::Active);
        assert(!active);
        let reviving = companion_paused(CompanionSandboxStatus::Reviving);
        assert(!reviving);
    }

    pub fn check_approval_url() {
        proof! { reveal_strlit("https"); reveal_strlit("/"); reveal_strlit("user"); reveal_strlit(""); }
        let origin = ApprovalOrigin { scheme: "https", host: Some("example.org"), username: "",
            password: None, query: None, fragment: None, path: "/" };
        let valid = approval_url(origin);
        assert(valid); // checks approval_url_rule with check_approval_url in agent_v2_approval_uses_only_a_configured_review_origin
        let credentials = approval_url(ApprovalOrigin { scheme: "https", host: Some("example.org"),
            username: "user", password: None, query: None, fragment: None, path: "/" });
        assert(!credentials);
    }

    pub fn check_approval_character() {
        let separator = approval_character('\\');
        assert(!separator); // checks approval_character_rule with check_approval_character in agent_v2_approval_uses_only_a_configured_review_origin
        let whitespace = approval_character('\u{2007}');
        assert(!whitespace);
        let control = approval_character('\u{007f}');
        assert(!control);
        let plain = approval_character('a');
        assert(plain);
    }

    pub fn check_approval_header() {
        let reviewer = approval_header(true, true, Some("https://example.org"));
        assert(reviewer == ApprovalHeader::Review); // checks approval_header_rule with check_approval_header in agent_v2_approval_uses_only_a_configured_review_origin
        let absent = approval_header(false, true, Some("https://example.org"));
        assert(absent == ApprovalHeader::Absent);
        let missing = approval_header(true, true, None);
        assert(missing == ApprovalHeader::Observe);
        let viewer = approval_header(true, false, Some("https://example.org"));
        assert(viewer == ApprovalHeader::Observe);
    }

    pub fn check_approval_inbox() {
        let inbox = approval_inbox(true, true, Some("https://example.org"), ApprovalEvent::Requested);
        assert(inbox == ApprovalProjection::ShowInbox); // checks approval_inbox_rule with check_approval_inbox in agent_v2_approval_uses_only_a_configured_review_origin
        let hidden = approval_inbox(true, false, Some("https://example.org"), ApprovalEvent::Requested);
        assert(hidden == ApprovalProjection::ClearInbox);
        let missing = approval_inbox(true, true, None, ApprovalEvent::Requested);
        assert(missing == ApprovalProjection::ClearInbox);
        let refused = approval_inbox(false, true, Some("https://example.org"), ApprovalEvent::Resolved);
        assert(refused == ApprovalProjection::Refuse);
    }

    pub fn check_approval_binding() {
        let empty = approval_binding(0, true);
        assert(empty == ApprovalBinding::Empty); // checks approval_binding_rule with check_approval_binding in agent_v2_approval_uses_only_a_configured_review_origin
        let commands = approval_binding(1, false);
        assert(commands == ApprovalBinding::Command);
        let messages = approval_binding(1, true);
        assert(messages == ApprovalBinding::Message);
    }

    pub fn check_approval_payload() {
        let exact = approval_payload(2048, 4192255, 0, 4194304);
        assert(exact == ApprovalPayload::Report); // checks approval_payload_rule with check_approval_payload in agent_v2_approval_uses_only_a_configured_review_origin
        let over = approval_payload(2048, 4192256, 0, 4194304);
        assert(over == ApprovalPayload::Reject);
        let partial = approval_payload(2048, 4192256, 1, 4194304);
        assert(partial == ApprovalPayload::Stop);
    }

    pub fn check_approval_next() {
        let frozen = approval_next(None, 5, None);
        assert(frozen.is_none()); // checks approval_next_rule with check_approval_next in agent_v2_approval_uses_only_a_configured_review_origin
        let retained = approval_next(Some(2), 5, None);
        assert(retained == Some(2));
        let partial = approval_next(None, 5, Some(4));
        assert(partial == Some(4));
        let complete = approval_next(Some(2), 5, Some(5));
        assert(complete.is_none());
    }

    pub fn check_approval_identity() {
        proof! { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("i"); reveal_strlit("j"); }
        let foreign = approval_identity("a", "i", "b", "i");
        assert(!foreign); // checks approval_identity_rule with check_approval_identity in agent_v2_approval_uses_only_a_configured_review_origin
        let replaced = approval_identity("a", "i", "a", "j");
        assert(!replaced);
        let current = approval_identity("a", "i", "a", "i");
        assert(current);
    }

    pub fn check_approval_turn() {
        let other = approval_turn(3, 1, 3, Some(4));
        assert(!other); // checks approval_turn_rule with check_approval_turn in agent_v2_approval_uses_only_a_configured_review_origin
        let duplicate = approval_turn(3, 2, 3, Some(3));
        assert(!duplicate);
        let current = approval_turn(3, 1, 3, Some(3));
        assert(current);
    }

    pub fn check_approval_read_path() {
        let single = approval_read_path(true);
        assert(single == ApprovalReader::SingleFence); // checks approval_read_path_rule with check_approval_read_path in agent_v2_approval_uses_only_a_configured_review_origin
        let ordinary = approval_read_path(false);
        assert(ordinary == ApprovalReader::Window);
    }

    pub fn check_approval_active_turn() {
        let head = approval_active_turn(Some(3), 3, ApprovalReader::Window);
        assert(head == ApprovalTurnRead::Read(3)); // checks approval_active_turn_rule with check_approval_active_turn in agent_v2_approval_uses_only_a_configured_review_origin
        let invalid = approval_active_turn(Some(0), 3, ApprovalReader::Window);
        assert(invalid == ApprovalTurnRead::Invalid);
        let future = approval_active_turn(Some(4), 3, ApprovalReader::Window);
        assert(future == ApprovalTurnRead::Invalid);
        let checked = approval_active_turn(Some(4), 3, ApprovalReader::SingleFence);
        assert(checked == ApprovalTurnRead::Read(4));
        let empty = approval_active_turn(None, 3, ApprovalReader::SingleFence);
        assert(empty == ApprovalTurnRead::Empty);
    }

    pub fn check_approval_retained() {
        let omitted = approval_retained(false, Some(true));
        assert(omitted.is_none()); // checks approval_retained_rule with check_approval_retained in agent_v2_approval_uses_only_a_configured_review_origin
        let opted_in = approval_retained(true, Some(false));
        assert(opted_in == Some(false));
        let missing = approval_retained::<bool>(true, None);
        assert(missing.is_none());
    }

    pub fn check_approval_visibility() {
        let redacted = approval_visibility(ApprovalOutput::ToolUpdate, true, false);
        assert(redacted == ApprovalVisibility::OmitToolContent); // checks approval_visibility_rule with check_approval_visibility in agent_v2_approval_uses_only_a_configured_review_origin
        let exit = approval_visibility(ApprovalOutput::ExitCode, true, false);
        assert(exit == ApprovalVisibility::Keep);
        let hidden = approval_visibility(ApprovalOutput::ToolOutput, true, false);
        assert(hidden == ApprovalVisibility::Hide);
        let report = approval_visibility(ApprovalOutput::ToolOutput, false, true);
        assert(report == ApprovalVisibility::Keep);
    }

    pub fn check_binding_response() {
        let changed = binding_response(true, BindingFailure::Conflict);
        assert(changed == BindingResponse::GenerationChanged); // checks binding_response_rule with check_binding_response in binding_refuses_stale_generation_before_provider_resolution
        let preparing = binding_response(false, BindingFailure::Conflict);
        assert(preparing == BindingResponse::Preparing);
        let refused = binding_response(false, BindingFailure::Forbidden);
        assert(refused == BindingResponse::Conceal);
    }

    pub fn check_provider_refusal() {
        let unavailable = provider_refusal(ProviderRefusal::SenderUnavailable);
        assert(unavailable == (503, Some(5))); // checks provider_refusal_rule with check_provider_refusal in binding_refuses_stale_generation_before_provider_resolution
        let denied = provider_refusal(ProviderRefusal::SenderInvalid);
        assert(denied == (403, None));
        let preparing = provider_refusal(ProviderRefusal::NotReady);
        assert(preparing == (429, Some(2)));
    }

    pub fn check_setup_decision() {
        let refused = setup_decision::<u64>(Err(SetupFailure::Forbidden));
        assert(refused == SetupDecision::Forbidden); // checks setup_decision_rule with check_setup_decision in binding_checks_both_event_schema_versions_before_resolution
        let absent = setup_decision::<u64>(Ok(None));
        assert(absent == SetupDecision::Retained);
        let value = 8u64;
        let found = setup_decision(Ok(Some(&value)));
        assert(found == SetupDecision::Deliver);
    }

    pub fn check_context_event() {
        let unsupported = context_event(1, Some(2), Some("event"));
        assert(unsupported.is_none()); // checks context_event_rule with check_context_event in binding_checks_both_event_schema_versions_before_resolution
        let missing = context_event(1, Some(1), None);
        assert(missing.is_none());
        let event = context_event(1, Some(1), Some("event"));
        assert(event == Some("event"));
    }

    pub fn check_binding_admission() {
        let absent = binding_admission(BindingAdmissionFailure::StoreMissing);
        assert(absent == BindingAdmission::Missing); // checks binding_admission_rule with check_binding_admission in binding_refuses_stale_generation_before_provider_resolution
        let aborted = binding_admission(BindingAdmissionFailure::KnownAborted);
        assert(aborted == BindingAdmission::Retry);
        let refused = binding_admission(BindingAdmissionFailure::NotAdmissible);
        assert(refused == BindingAdmission::NotAdmissible);
        let conflict = binding_admission(BindingAdmissionFailure::KeyConflict);
        assert(conflict == BindingAdmission::KeyConflict);
    }

    pub fn check_retained_conflict() {
        let record = 7u64;
        let found = retained_conflict::<u64,u8>(Ok(Some(&record)));
        assert(found == RetainedConflict::KeyReused); // checks retained_conflict_rule with check_retained_conflict in binding_refuses_stale_generation_before_provider_resolution
        let absent = retained_conflict::<u64,u8>(Ok(None));
        assert(absent == RetainedConflict::OrdinaryConflict);
        let failure = retained_conflict::<u64,u8>(Err(&1u8));
        assert(failure == RetainedConflict::ReadFailure);
    }

    pub fn check_binding_context_read() {
        let setup = 1u8;
        let credential = 2u8;
        let first = binding_context_read(Some(&setup), Some(&credential), true);
        assert(first == BindingContextRead::Setup(RetainedRead::Buffered)); // checks binding_context_read_rule with check_binding_context_read in event_context_distinguishes_missing_and_non_binding_credentials
        let unavailable = binding_context_read(Some(&setup), None::<&u8>, true);
        assert(unavailable == BindingContextRead::Retained(RetainedRead::Buffered));
        let retained = binding_context_read(None::<&u8>, Some(&credential), false);
        assert(retained == BindingContextRead::Retained(RetainedRead::Direct));
    }

    pub fn check_control_read() {
        let caller = 1u8;
        let request = 2u8;
        let missing = control_read(Some(&caller), None::<&u8>, true, None::<&u8>);
        assert(missing == ControlRead::Unauthenticated); // checks control_read_rule with check_control_read in control_routes_keep_credential_and_query_precedence
        let query = control_read(Some(&caller), Some(&caller), true, None::<&u8>);
        assert(query == ControlRead::Query);
        let read = control_read(Some(&caller), None::<&u8>, false, Some(&request));
        assert(read == ControlRead::Permit);
    }

    pub fn check_control_header() {
        let repeated = control_header(Some(&[b'k']), Some(&[b'k']));
        assert(!repeated); // checks control_header_rule with check_control_header in control_routes_keep_credential_and_query_precedence
        let missing = control_header(None, None);
        assert(!missing);
        let single = control_header(Some(&[b'k']), None);
        assert(single);
    }

    pub fn check_control_key() {
        proof! {
            reveal_strlit("key"); reveal_strlit(" "); reveal_strlit("\n");
            assert("key"@ =~= seq!['k','e','y']);
            assert(" "@ =~= seq![' ']);
            assert("\n"@ =~= seq!['\n']);
            is_ascii_spec_bytes("key");
            assert("key".spec_bytes() =~= seq![107u8, 101u8, 121u8]);
        }
        let accepted = control_key(Some("key"));
        assert(accepted == Some("key")); // checks control_key_rule with check_control_key in control_routes_keep_credential_and_query_precedence
        let blank = control_key(Some(" "));
        assert(blank.is_none());
        let invalid = control_key(Some("\n"));
        assert(invalid.is_none());
    }

    pub fn check_control_coordinates() {
        let absent = control_coordinates(0, 0, "", "");
        assert(absent == ControlCoordinates::Turn); // checks control_coordinates_rule with check_control_coordinates in control_routes_keep_credential_and_query_precedence
        let invalid = control_coordinates(1, u64::MAX, "", "");
        assert(invalid == ControlCoordinates::Revision);
        proof! { reveal_strlit(""); assert(""@ =~= seq![]); }
        let agent = control_coordinates(1, 1, "", "");
        assert(agent == ControlCoordinates::Agent);
    }

    pub fn check_control_origin() {
        let approval = control_origin(ControlCommand::ResolveApproval);
        assert(approval); // checks control_origin_rule with check_control_origin in control_routes_keep_credential_and_query_precedence
        let cancel = control_origin(ControlCommand::Cancel);
        assert(!cancel);
        let steer = control_origin(ControlCommand::Steer);
        assert(!steer);
    }

    pub fn check_queued_distinct() {
        proof! { reveal_strlit("a"); reveal_strlit("b"); }
        let same = queued_distinct("a", "a");
        assert(!same); // checks queued_distinct_rule with check_queued_distinct in control_routes_keep_credential_and_query_precedence
        let other = queued_distinct("a", "b");
        assert(other);
    }

    pub fn check_queued_limit() {
        let default = queued_limit(None, None);
        assert(default == Some(4)); // checks queued_limit_rule with check_queued_limit in queued_inputs_enforce_their_exclusive_order
        let invalid = queued_limit(Some(0), Some(2));
        assert(invalid.is_none());
        let oversized = queued_limit(Some(2), Some(5));
        assert(oversized.is_none());
        let maximum = queued_limit(Some(i64::MAX as u64), Some(1));
        assert(maximum == Some(1));
    }

    pub fn check_queued_row() {
        let seen = queued_row(Some(4), 4);
        assert(!seen); // checks queued_row_rule with check_queued_row in queued_inputs_enforce_their_exclusive_order
        let next = queued_row(Some(4), 5);
        assert(next);
        let first = queued_row(None, 1);
        assert(first);
    }

    pub fn check_queued_cursor() {
        let next = queued_cursor(Some(4), Some(5));
        assert(next == Some(4)); // checks queued_cursor_rule with check_queued_cursor in queued_inputs_enforce_their_exclusive_order
        let end = queued_cursor(Some(4), None);
        assert(end.is_none());
        let empty = queued_cursor(None, None);
        assert(empty.is_none());
    }

    pub fn check_queued_eligibility() {
        let unrequested = queued_eligibility(false, true);
        assert(unrequested.is_none()); // checks queued_eligibility_rule with check_queued_eligibility in queued_inputs_enforce_their_exclusive_order
        let disabled = queued_eligibility(true, false);
        assert(disabled == Some(false));
        let enabled = queued_eligibility(true, true);
        assert(enabled == Some(true));
    }

    pub fn check_control_body() {
        let data = control_body(ControlBodyKind::Data);
        assert(data == Some(422)); // checks control_body_rule with check_control_body in control_routes_keep_credential_and_query_precedence
        let invalid = control_body(ControlBodyKind::Json);
        assert(invalid == Some(400));
        let accepted = control_body(ControlBodyKind::Decoded);
        assert(accepted.is_none());
    }

    pub fn check_send_now_preference() {
        let quoted = [b'"', b'a'];
        let refused = send_now_preference(&quoted);
        assert(!refused); // checks send_now_preference_rule with check_send_now_preference in queued_inputs_enforce_their_exclusive_order
        let plain = [b'a', b',', b'b'];
        assert(plain@ == seq![b'a', b',', b'b']);
        let accepted = send_now_preference(&plain);
        assert(accepted);
    }

    pub fn check_receipt_path() {
        proof! { reveal_strlit("POST"); reveal_strlit("GET"); reveal_strlit("/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup"); }
        let path = Some("/api/v2/agents/{agent_id}/responses/{response_id}/controls/lookup");
        let timed = receipt_path(path, "POST");
        assert(timed == ReceiptPath::Timed); // checks receipt_path_rule with check_receipt_path in control_receipt_preserves_private_refusal_order
        let read = receipt_path(path, "GET");
        assert(read == ReceiptPath::Private);
        let other = receipt_path(None, "POST");
        assert(other == ReceiptPath::Other);
    }

    pub fn check_receipt_completion() {
        let reply = 1u8;
        let late = receipt_completion(0, Some(&reply));
        assert(!late); // checks receipt_completion_rule with check_receipt_completion in control_receipt_preserves_private_refusal_order
        let timely = receipt_completion(1, Some(&reply));
        assert(timely);
        let missing = receipt_completion::<u8>(1, None);
        assert(!missing);
    }

    pub fn check_receipt_budget() {
        let shorter = receipt_budget(Some(2_000_000_000), 2_000_000_000);
        assert(shorter == ReceiptDeadlineChoice::Ingress); // checks receipt_budget_rule with check_receipt_budget in control_receipt_preserves_private_refusal_order
        let longer = receipt_budget(Some(3_000_000_000), 2_000_000_000);
        assert(longer == ReceiptDeadlineChoice::Data);
        let no_limit = receipt_budget(None, 2_000_000_000);
        assert(no_limit == ReceiptDeadlineChoice::Data);
    }

    pub fn check_receipt_command() {
        let cancel = receipt_command(ControlCommand::Cancel);
        assert(cancel); // checks receipt_command_rule with check_receipt_command in control_receipt_preserves_private_refusal_order
        let approval = receipt_command(ControlCommand::ResolveApproval);
        assert(!approval);
        let steer = receipt_command(ControlCommand::Steer);
        assert(!steer);
    }

    pub fn check_receipt_refusal() {
        let caller = 1u8;
        let hidden = receipt_refusal(false, false, None, None::<&u8>, None::<&u8>);
        assert(hidden == ReceiptRefusal::Missing); // checks receipt_refusal_rule with check_receipt_refusal in control_receipt_preserves_private_refusal_order
        let missing = receipt_refusal(true, true, Some(BindingSource::Binding), None::<&u8>, None::<&u8>);
        assert(missing == ReceiptRefusal::Authentication);
        let binding = receipt_refusal(true, true, Some(BindingSource::Binding), Some(&caller), None::<&u8>);
        assert(binding == ReceiptRefusal::Forbidden);
        let control = receipt_refusal(true, false, Some(BindingSource::Binding), Some(&caller), Some(&caller));
        assert(control == ReceiptRefusal::Admit);
    }

    pub fn check_receipt_key() {
        let repeated = receipt_key(Some("key"), Some(&[b'k']));
        assert(repeated.is_none()); // checks receipt_key_rule with check_receipt_key in control_receipt_preserves_private_refusal_order
        let supplied = receipt_key(Some("key"), None);
        assert(supplied == Some("key"));
        let missing = receipt_key(None, None);
        assert(missing.is_none());
    }

    pub fn check_receipt_observation() {
        let miss = receipt_observation::<u64>(BindingSource::Independent, Ok(None));
        assert(miss == ReceiptObservation::Unknown); // checks receipt_observation_rule with check_receipt_observation in control_receipt_preserves_private_refusal_order
        let refused = receipt_observation::<u64>(BindingSource::Independent, Err(ReceiptError::Revoked));
        assert(refused == ReceiptObservation::Unauthenticated);
        let other = receipt_observation::<u64>(BindingSource::Retained, Err(ReceiptError::Revoked));
        assert(other == ReceiptObservation::Refusal);
    }

    pub fn check_receipt_after() {
        reveal_with_fuel(decimal_value, 4);
        let zero = [b'0'];
        assert(zero@ == seq![48u8]);
        let missing = receipt_after(&zero);
        assert(missing.is_none()); // checks receipt_after_rule with check_receipt_after in command_review_requires_a_positive_decimal_position
        let sequence = [b'8'];
        assert(sequence@ == seq![56u8]);
        let valid = receipt_after(&sequence);
        assert(valid == Some(8));
        let padded = [b'0', b'8'];
        assert(padded@ == seq![48u8, 56u8]);
        let rejected = receipt_after(&padded);
        assert(rejected.is_none());
    }

    pub fn check_input_receipt() {
        let event = 1u8;
        let event_source = input_receipt(Some(&event), true);
        assert(event_source == InputReceipt::ExternalEvent); // checks input_receipt_rule with check_input_receipt in control_receipt_preserves_private_refusal_order
        let read = input_receipt::<u8>(None, true);
        assert(read == InputReceipt::ReadOnly);
        let legacy = input_receipt::<u8>(None, false);
        assert(legacy == InputReceipt::Legacy);
    }

    pub fn check_interruption_text() {
        proof! {
            reveal_strlit("a"); reveal_strlit(" ");
            assert("a"@ =~= seq!['a']);
            assert(" "@ =~= seq![' ']);
            is_ascii_spec_bytes("a");
            assert("a".spec_bytes() =~= seq![97u8]);
        }
        let exact = interruption_text("a", 1);
        assert(exact); // checks interruption_text_rule with check_interruption_text in command_review_requires_a_positive_decimal_position
        let short = interruption_text("a", 0);
        assert(!short);
        let blank = interruption_text(" ", 1);
        assert(!blank);
    }

    pub fn check_interruption_result() {
        let stale = interruption_result::<u8>(Err(InterruptionFailure::NotAdmitted));
        assert(stale == InterruptionResult::Stale); // checks interruption_result_rule with check_interruption_result in command_review_requires_a_positive_decimal_position
        let accepted = interruption_result(Ok(&1u8));
        assert(accepted == InterruptionResult::Accepted);
        let unsupported = interruption_result::<u8>(Err(InterruptionFailure::CapabilityUnsupported));
        assert(unsupported == InterruptionResult::Unsupported);
        let refused = interruption_result::<u8>(Err(InterruptionFailure::Admission));
        assert(refused == InterruptionResult::Refused);
    }

    pub fn check_response_read_policy() {
        let secured = response_read_policy(ReadPolicy::Concealed);
        assert(secured); // checks response_read_policy_rule with check_response_read_policy in control_receipt_preserves_private_refusal_order
        let output = response_read_policy(ReadPolicy::RetainedOutput);
        assert(!output);
    }

    pub fn check_review_limit() {
        let exact = review_limit(Some(4), 4);
        assert(exact == Some(4)); // checks review_limit_rule with check_review_limit in command_review_requires_a_positive_decimal_position
        let default = review_limit(None, 4);
        assert(default == Some(4));
        let empty = review_limit(Some(0), 4);
        assert(empty.is_none());
        let oversized = review_limit(Some(5), 4);
        assert(oversized.is_none());
    }

    pub fn check_submission_body(caller: Option<&str>, body: Result<u64, ()>) {
        let denied = submission_body::<u64, u64>(None, Err(()));
        assert(denied == Err(SubmissionProblem::Credential));
        let malformed = submission_body::<u64, u64>(Some(1), Err(()));
        assert(malformed == Err(SubmissionProblem::Json)); // checks submission_body_rule with check_submission_body in submission_rejects_invalid_fields_in_order
        let ready = submission_body(Some(7u64), Ok(5u64));
        assert(ready == Ok((7, 5)));
        let result = submission_body(caller, body);
        assert((result == Err(SubmissionProblem::Credential)) == caller.is_none());
        assert((result == Err(SubmissionProblem::Json)) == (caller.is_some() && body.is_err()));
        if let Ok((who, value)) = result {
            assert(caller == Some(who) && body == Ok(value));
        }
    }

    pub fn check_submission_key(first: Option<Result<&str, ()>>, second: Option<&[u8]>) {
        let repeated = submission_key(Some(Err(())), Some(b"x"));
        assert(repeated == Err(SubmissionProblem::DuplicateKey)); // checks submission_key_rule with check_submission_key in submission_rejects_invalid_fields_in_order
        let fresh = submission_key(None, None);
        assert(fresh == Ok(None));
        let single = submission_key(Some(Ok("key")), None);
        assert(single == Ok(Some("key")));
        let result = submission_key(first, second);
        assert((result == Err(SubmissionProblem::DuplicateKey)) == second.is_some());
        if second.is_none() {
            assert(result == match first {
                None => Ok(None),
                Some(Err(_)) => Err(SubmissionProblem::Key),
                Some(Ok(key)) => Ok(Some(key)),
            });
        }
    }

    pub fn check_submission_path(
        source: BindingSource, event: Option<&u64>, generation: Option<Option<u64>>,
        alias: Option<&str>, conversation: Option<&u64>, key: Option<&str>, minimal: bool,
    ) {
        let denied = submission_path(BindingSource::Delegated, Some(&2u64), Some(None), Some("a"), None, Some("key"), true);
        assert(denied == Err(SubmissionProblem::Event));
        let minimal_path = submission_path::<&str, u64>(BindingSource::Retained, None, None, Some("a"), None, Some("key"), true);
        assert(minimal_path == Ok(SubmissionPath::Minimal)); // checks submission_path_rule with check_submission_path in submission_rejects_invalid_fields_in_order
        let bound = submission_path(BindingSource::Binding, Some(&2u64), Some(Some(5)), Some("a"), Some(&3u64), Some("key"), true);
        assert(bound == Ok(SubmissionPath::Binding { generation: Some(5), parse_alias: None }));
        let result = submission_path(source, event, generation, alias, conversation, key, minimal);
        assert((result == Ok(SubmissionPath::Minimal)) == (!(source is Binding)
            && event.is_none() && generation.is_none() && alias.is_some() && key.is_some() && minimal));
        if let Ok(SubmissionPath::Binding { generation: chosen, parse_alias }) = result {
            assert(source is Binding);
            assert(chosen == generation.unwrap_or(None));
            assert(chosen.is_none() || chosen->Some_0 > 0);
            assert(parse_alias == if conversation.is_some() { None } else { alias });
        }
        assert((result == Err(SubmissionProblem::Event)) == (!(source is Binding) && event.is_some()));
    }

    pub fn check_submission_alias(url: &str, selected: &str) {
        proof! { reveal_strlit("a"); reveal_strlit("b"); }
        let different = submission_alias("a", "b");
        assert(!different); // checks submission_alias_rule with check_submission_alias in binding_refuses_stale_generation_before_provider_resolution
        let matched = submission_alias("a", "a");
        assert(matched);
        let result = submission_alias(url, selected);
        assert(result == (url@ == selected@));
    }

    pub fn check_submission_revision(event: Option<&u64>, revision: Option<u64>) {
        let absent = submission_revision::<u64>(None, Some(5));
        assert(absent.is_none()); // checks submission_revision_rule with check_submission_revision in binding_checks_both_event_schema_versions_before_resolution
        let event_revision = submission_revision(Some(&2u64), Some(5));
        assert(event_revision == Some(5));
        let result = submission_revision(event, revision);
        assert(result.is_some() == (event.is_some() && revision.is_some()));
        assert(result.is_none() || result == revision);
    }

    pub fn check_submission_failure(
        source: BindingSource, failure: SubmissionFailure, event: Option<&u64>,
        revision: Option<u64>, key: Option<&str>,
    ) {
        let retained = submission_failure(BindingSource::Binding, SubmissionFailure::KeyConflict, Some(&2u64), Some(4), Some("key"));
        assert(retained == SubmissionRefusal::RetainedConflict); // checks submission_failure_rule with check_submission_failure in binding_checks_both_event_schema_versions_before_resolution
        let replay = submission_failure(BindingSource::Binding, SubmissionFailure::KeyConflict, Some(&2u64), None, Some("key"));
        assert(replay == SubmissionRefusal::ReplaySender);
        let aborted = submission_failure::<u64>(BindingSource::Delegated, SubmissionFailure::RolledBack, None, None, Some("key"));
        assert(aborted == SubmissionRefusal::Aborted);
        let ghost conflict = failure is KeyConflict;
        let ghost rollback = failure is RolledBack;
        let result = submission_failure(source, failure, event, revision, key);
        assert((result == SubmissionRefusal::ReplaySender) == (source is Binding && conflict && event.is_some() && revision.is_none()));
        assert((result == SubmissionRefusal::Aborted) == (!(source is Binding) && rollback && key.is_some()));
        assert((result == SubmissionRefusal::KeyConflict) == (!(source is Binding) && conflict));
    }

    pub fn check_minimal_receipt(position: Option<Ordering>, response: Option<&str>) {
        let expired = minimal_receipt(Some(Ordering::Equal), Some("reply"));
        assert(expired == Err(MinimalReceiptFailure::Expired)); // checks minimal_receipt_rule with check_minimal_receipt in submission_rejects_invalid_fields_in_order
        let ok = minimal_receipt(Some(Ordering::Less), Some("reply"));
        assert(ok == Ok("reply"));
        let missing = minimal_receipt(None, None);
        assert(missing == Err(MinimalReceiptFailure::MissingResponse));
        let result = minimal_receipt(position, response);
        let ghost timely = position is None || position->Some_0 is Less;
        assert((result == Err(MinimalReceiptFailure::Expired)) == !timely);
        assert(result.is_ok() == (timely && response.is_some()));
        if let Ok(id) = result { assert(response == Some(id)); }
    }

    pub fn check_submission_envelope(status: u16) {
        let retry = submission_envelope(503);
        assert(retry == ("server_error", Some("1"))); // checks submission_envelope_rule with check_submission_envelope in submission_rejects_invalid_fields_in_order
        let forbidden = submission_envelope(403);
        assert(forbidden == ("invalid_request_error", None));
        let (kind, delay) = submission_envelope(status);
        proof! { reveal_strlit("server_error"); reveal_strlit("invalid_request_error"); }
        assert((kind == "server_error") == (500 <= status < 600));
        assert((delay == Some("1")) == (status == 429 || status == 503));
    }

    pub fn check_read_action(failure: ResponseReadFailure<u64,u64>) {
        let both = read_action::<u64, u64>(ResponseReadFailure::SourceAndRelease { source: 6, release: 7 });
        assert(both == ReadAction::Read(7)); // checks read_action_rule with check_read_action in response_read_preserves_missing_and_unauthenticated_refusals
        let review = read_action::<u64, u64>(ResponseReadFailure::ReviewRequired);
        assert(review == ReadAction::Review);
        let invalid = read_action::<u64, u64>(ResponseReadFailure::Receipt);
        assert(invalid == ReadAction::Server);
        let ghost original = failure;
        let result = read_action(failure);
        assert((result is Review) == (original is ReviewRequired));
        assert((result is Page) == (original is Pagination));
        assert(match original {
            ResponseReadFailure::SourceAndRelease { release, .. } => result == ReadAction::Read(release),
            _ => true,
        });
    }

    pub fn check_read_stream_code(failure: &ResponseReadFailure<u64,u64>) {
        let denied = read_stream_code::<u64, u64>(&ResponseReadFailure::ReviewRequired);
        assert(denied == "response_review_required"); // checks read_stream_code_rule with check_read_stream_code in response_read_preserves_missing_and_unauthenticated_refusals
        let missing = read_stream_code::<u64, u64>(&ResponseReadFailure::Receipt);
        assert(missing == "response_observation_unavailable");
        let result = read_stream_code(failure);
        proof! { reveal_strlit("response_review_required"); reveal_strlit("response_observation_unavailable"); }
        assert((result == "response_review_required") == (failure is ReviewRequired));
    }

    pub fn check_read_disclosure(fault: ReadFault) {
        let missing = read_disclosure(ReadFault::Missing);
        assert(missing == ReadDisclosure::Missing); // checks read_disclosure_rule with check_read_disclosure in response_read_preserves_missing_and_unauthenticated_refusals
        let mismatch = read_disclosure(ReadFault::Mismatch);
        assert(mismatch == ReadDisclosure::Review);
        let other = read_disclosure(ReadFault::Integrity);
        assert(other == ReadDisclosure::Unavailable);
        let result = read_disclosure(fault);
        assert((result == ReadDisclosure::Review) == (fault is Mismatch));
        assert((result == ReadDisclosure::Missing) == (fault is Missing));
    }

    pub fn check_source_observation(fault: ReadFault, error: u64) {
        let blocked = source_observation(ReadFault::Mismatch, 7u64);
        assert(blocked == Err(()));
        let original = source_observation(ReadFault::Dependency, 8u64);
        assert(original == Ok(8)); // checks source_observation_rule with check_source_observation in response_read_preserves_missing_and_unauthenticated_refusals
        let result = source_observation(fault, error);
        assert(result.is_err() == (fault is Mismatch));
        assert(result.is_ok() ==> result == Ok(error));
    }

    pub fn check_read_advanced(source: Option<ReadFault>) {
        let refused = read_advanced(Some(ReadFault::Mismatch));
        assert(!refused); // checks read_advanced_rule with check_read_advanced in response_read_preserves_missing_and_unauthenticated_refusals
        let advanced = read_advanced(Some(ReadFault::Advanced));
        assert(advanced);
        let absent = read_advanced(None);
        assert(!absent);
        let result = read_advanced(source);
        assert(result == (source is Some && source->Some_0 is Advanced));
    }

    pub fn check_read_recovery(fault: ReadFault, lost: Option<bool>) {
        let held = read_recovery(ReadFault::Dependency, Some(false));
        assert(!held); // checks read_recovery_rule with check_read_recovery in response_read_preserves_missing_and_unauthenticated_refusals
        let lost_actor = read_recovery(ReadFault::Dependency, Some(true));
        assert(lost_actor);
        let denied = read_recovery(ReadFault::Mismatch, Some(true));
        assert(!denied);
        let result = read_recovery(fault, lost);
        assert(result == (fault is Dependency && lost == Some(true)));
    }

    pub fn check_read_review(observed: (bool, Option<u64>)) {
        let held = read_review((true, Some(7u64)));
        assert(held == Err(())); // checks read_review_rule with check_read_review in response_read_preserves_missing_and_unauthenticated_refusals
        let visible = read_review((false, Some(7u64)));
        assert(visible == Ok(Some(7)));
        let result = read_review(observed);
        assert(result.is_err() == observed.0);
        assert(result.is_ok() ==> result == Ok(observed.1));
    }

    pub fn check_read_category(fault: ReadFault, fallback: &'static str) {
        let corrupt = read_category_name(ReadFault::Integrity, "other");
        assert(corrupt == "integrity"); // checks read_category_rule with check_read_category in response_read_preserves_missing_and_unauthenticated_refusals
        let advanced = read_category_name(ReadFault::Advanced, "other");
        assert(advanced == "capture_advanced");
        let result = read_category_name(fault, fallback);
        assert(!(fault is Integrity || fault is Advanced) ==> result == fallback);
    }

    pub fn check_read_custody(lost: Option<bool>) {
        let absent = read_custody(None);
        assert(absent == "none"); // checks read_custody_rule with check_read_custody in response_read_preserves_missing_and_unauthenticated_refusals
        let held = read_custody(Some(false));
        assert(held == "held");
        let changed = read_custody(Some(true));
        assert(changed == "lost");
        let result = read_custody(lost);
        proof! { reveal_strlit("held"); reveal_strlit("none"); reveal_strlit("lost"); }
        assert((result == "lost") == (lost == Some(true)));
        assert((result == "held") == (lost == Some(false)));
    }

    pub fn check_sender_route(router: Option<u64>, event: Option<&str>) {
        let absent = sender_route(Some(5u64), None::<&str>);
        assert(absent.is_none());
        let pair = sender_route(Some(5u64), Some("event"));
        assert(pair == Some((5, "event"))); // checks sender_route_rule with check_sender_route in binding_checks_both_event_schema_versions_before_resolution
        let result = sender_route(router, event);
        assert(result.is_some() == (router.is_some() && event.is_some()));
        if let Some((r, e)) = result {
            assert(router == Some(r) && event == Some(e));
        }
    }

    pub fn check_sender_observation(stored: Option<u64>) {
        let retained = sender_observation(Some(8u64));
        assert(retained == Ok(8)); // checks sender_observation_rule with check_sender_observation in binding_refuses_stale_generation_before_provider_resolution
        let fresh = sender_observation::<u64>(None);
        assert(fresh == Err(()));
        let result = sender_observation(stored);
        assert(result.is_ok() == stored.is_some());
        if let Ok(value) = result {
            assert(stored == Some(value));
        }
    }

    pub fn check_sender_prefix(content: &mut Vec<u64>, text: u64)
        requires old(content).len() < usize::MAX,
    {
        let mut example = Vec::new();
        example.push(9u64);
        assert(example@ =~= seq![9u64]);
        sender_prefix(&mut example, 5u64);
        assert(example@.len() == 2);
        assert(example@[0] == 5u64);
        assert(example@[1] == 9u64); // checks sender_prefix_rule with check_sender_prefix in binding_checks_both_event_schema_versions_before_resolution
        let ghost original = content@;
        sender_prefix(content, text);
        assert(content@.len() == original.len() + 1);
        assert(content@[0] == text);
        assert forall|i: int| 0 <= i < original.len() implies #[trigger] content@[i+1] == original[i] by {}
    }

    pub fn check_receipt_read(original: ResponseReceipt<'_>, current: ResponseReceipt<'_>, review: bool) {
        let observed = ResponseReceipt { command: "c", agent: "a", response: Some("r"), admitted: "t", order: 1, cursor: 9 };
        let changed = ResponseReceipt { cursor: 10, ..observed };
        let refused = receipt_read(observed, changed, true);
        assert(refused == ReceiptRead::Mismatch); // checks receipt_read_rule with check_receipt_read in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let ready = receipt_read(observed, observed, false);
        assert(ready == ReceiptRead::Continue);
        let held = receipt_read(observed, observed, true);
        assert(held == ReceiptRead::Review);
        let result = receipt_read(original, current, review);
        assert((result is Review) == (review && !(result is Mismatch)));
        if !matches!(result, ReceiptRead::Mismatch) {
            assert(original.command@ == current.command@ && original.agent@ == current.agent@);
            assert(original.order == current.order && original.cursor == current.cursor);
            assert(original.admitted@ == current.admitted@);
            assert(match (original.response, current.response) {
                (Some(left), Some(right)) => left@ == right@,
                (None, None) => true,
                _ => false,
            });
        }
    }

    pub fn check_binding_release(buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>) {
        let original = ResponseDispatch { agent: "a", command: "c", operation: 1, fence: 7, turn: 8, fenced_at: "t" };
        let changed = ResponseDispatch { operation: 2, ..original };
        let denied = binding_release(Some(original), Some(changed));
        assert(denied == BindingRelease::Review); // checks binding_release_rule with check_binding_release in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let first = binding_release(None, Some(original));
        assert(first == BindingRelease::Refresh);
        let equal = binding_release(Some(original), Some(original));
        assert(equal == BindingRelease::Send);
        let result = binding_release(buffered, current);
        if let (Some(a), Some(b)) = (buffered, current) {
            assert((result is Send) == (a.agent@ == b.agent@ && a.command@ == b.command@
                && a.operation == b.operation && a.fence == b.fence && a.turn == b.turn
                && a.fenced_at@ == b.fenced_at@));
        }
        assert((result is Refresh) == (buffered is None && current is Some));
        assert((result is Review) == (buffered is Some && !(result is Send)));
    }

    pub fn check_binding_refresh(
        prepare: bool, first: bool, buffered: Option<ResponseDispatch<'_>>, current: Option<ResponseDispatch<'_>>,
    ) {
        let refused = binding_refresh(true, true, None, None);
        assert(!refused); // checks binding_refresh_rule with check_binding_refresh in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let accepted = binding_refresh(false, true, None, None);
        assert(accepted);
        let result = binding_refresh(prepare, first, buffered, current);
        if result {
            assert(!(prepare && first && current is None));
            assert(buffered is Some ==> current is Some);
            if let (Some(a), Some(b)) = (buffered, current) {
                assert(a.agent@ == b.agent@ && a.command@ == b.command@);
                assert(a.operation == b.operation && a.fence == b.fence && a.turn == b.turn);
                assert(a.fenced_at@ == b.fenced_at@);
            }
        }
    }

    pub fn check_legacy_start(after: Option<u64>, count: u64) {
        let denied = legacy_start(Some(3), 3);
        assert(denied.is_none()); // checks legacy_start_rule with check_legacy_start in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let end = legacy_start(Some(2), 3);
        assert(end == Some(3));
        let empty = legacy_start(None, 0);
        assert(empty == Some(0));
        let result = legacy_start(after, count);
        assert(result.is_none() == (after is Some && after->Some_0 >= count));
        if let Some(next) = result {
            assert(next <= count);
            assert(next as int == (if after is None { 0int } else { after->Some_0 as int + 1 }));
        }
    }

    pub fn check_response_frame_id(kind: &str, number: Option<u64>) {
        let error = response_frame_id("error", Some(5));
        assert(error == ResponseFrameId::Unnumbered); // checks frame_id_rule with check_response_frame_id in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let durable = response_frame_id("response.created", Some(0));
        proof! { reveal_strlit("error"); reveal_strlit("response.created"); }
        assert(durable == ResponseFrameId::Number(0));
        let invalid = response_frame_id("response.created", None);
        assert(invalid == ResponseFrameId::Invalid);
        let result = response_frame_id(kind, number);
        assert((result is Unnumbered) == (kind@ == "error"@));
        assert((result is Invalid) == (kind@ != "error"@ && number is None));
        if let ResponseFrameId::Number(n) = result { assert(number == Some(n)); }
    }

    pub fn check_observation_notice(code: &str) {
        let review = observation_notice("response_review_required");
        assert(review == ObservationNotice::Review); // checks observation_notice_rule with check_observation_notice in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let page = observation_notice("response_pagination_required");
        assert(page == ObservationNotice::Pagination);
        proof! { reveal_strlit("response_review_required"); reveal_strlit("response_pagination_required"); reveal_strlit("other"); }
        let ordinary = observation_notice("other");
        assert(ordinary == ObservationNotice::Ended);
        let result = observation_notice(code);
        assert((result is Review) == (code@ == "response_review_required"@));
        assert((result is Pagination) == (code@ == "response_pagination_required"@));
    }

    pub fn check_response_page_entry(count: usize, used: usize, size: usize, limit: usize) {
        let full = response_page_entry(200, 6, 4, 10);
        assert(full == ResponsePageEntry::NextPage); // checks response_page_entry_rule with check_response_page_entry in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let last = response_page_entry(199, 6, 4, 10);
        assert(last == ResponsePageEntry::Add(10));
        let large = response_page_entry(200, 6, 11, 10);
        assert(large == ResponsePageEntry::TooLarge);
        let result = response_page_entry(count, used, size, limit);
        assert((result is TooLarge) == (size > limit));
        assert((result is NextPage) == (size <= limit && (count >= 200 || used as int + size as int > limit)));
        if let ResponsePageEntry::Add(total) = result { assert(total as int == used as int + size as int); }
    }

    pub fn check_response_page_seen(more: bool, through: u64, head: u64) {
        let partial = response_page_seen(true, 9, 9);
        assert(!partial); // checks response_page_seen_rule with check_response_page_seen in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let finished = response_page_seen(false, 9, 9);
        assert(finished);
        let stale = response_page_seen(false, 8, 9);
        assert(!stale);
        let result = response_page_seen(more, through, head);
        assert(result == (!more && through == head));
    }

    pub fn check_replay_opening(enabled: bool, observed: Option<&str>, known_bound: Option<bool>) {
        let queued = replay_opening(true, Some("agt_x"), Some(false));
        assert(queued == ReplayOpening::Queued); // checks replay_opening_rule with check_replay_opening in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let active = replay_opening(true, Some("agt_x"), Some(true));
        assert(active == ReplayOpening::Probe);
        let ordinary = replay_opening::<u64>(true, None, Some(true));
        assert(ordinary == ReplayOpening::Preflight);
        let result = replay_opening(enabled, observed, known_bound);
        assert((result is Probe) == (enabled && observed.is_some() && known_bound == Some(true)));
        assert((result is Queued) == (known_bound == Some(false)));
        assert((result is Shared) == (enabled && observed.is_some() && known_bound.is_none()));
    }

    pub fn check_replay_format(paged: bool, indexed: bool) {
        let ordinary = replay_format(false, false);
        assert(!ordinary); // checks replay_format_rule with check_replay_format in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let enabled = replay_format(true, false);
        assert(enabled);
        let indexed_only = replay_format(false, true);
        assert(indexed_only);
        let result = replay_format(paged, indexed);
        assert(result == (paged || indexed));
    }

    pub fn check_observation_failure(failed: bool, code: &'static str) {
        let already = observation_failure(true, "failure");
        assert(already.is_none()); // checks observation_failure_rule with check_observation_failure in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let first = observation_failure(false, "failure");
        assert(first == Some("failure"));
        let result = observation_failure(failed, code);
        assert(result.is_none() == failed);
        assert(result.is_some() ==> result == Some(code));
    }

    pub fn check_replay_fallback(observation: Option<&u64>, personal: bool, enabled: bool) {
        let denied = replay_fallback::<u64>(None, false, true);
        assert(!denied); // checks replay_fallback_rule with check_replay_fallback in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let allowed = replay_fallback::<u64>(None, true, true);
        assert(allowed);
        let held = replay_fallback(Some(&8u64), true, true);
        assert(!held);
        let result = replay_fallback(observation, personal, enabled);
        assert(result == (personal && enabled && observation.is_none()));
    }

    pub fn check_agent_read_refusal(fault: AgentReadFault) {
        let denied = agent_read_refusal(AgentReadFault::UnsafeShare);
        assert(denied == AgentRefusal::Missing); // checks agent_read_refusal_rule with check_agent_read_refusal in agent_event_errors_keep_the_public_status_code_and_detail
        let unavailable = agent_read_refusal(AgentReadFault::Other);
        assert(unavailable == AgentRefusal::Unavailable);
        let invalid = agent_read_refusal(AgentReadFault::InvalidPage);
        assert(invalid == AgentRefusal::BeyondHead);
        let ghost integrity = fault is Corrupt;
        let ghost hidden = fault is Forbidden || fault is AccessDenied || fault is UnsafeShare || fault is NotMember;
        let result = agent_read_refusal(fault);
        assert((result is History) == integrity);
        assert(hidden ==> result is Missing);
    }

    pub fn check_cursor_refusal(fault: CursorRefusal) {
        let foreign = cursor_refusal(CursorRefusal::WrongIncarnation);
        assert(foreign == AgentRefusal::Incarnation); // checks cursor_refusal_rule with check_cursor_refusal in agent_event_refuses_a_foreign_cursor_before_its_bound
        let invalid = cursor_refusal(CursorRefusal::Malformed);
        assert(invalid == AgentRefusal::Cursor);
        let future = cursor_refusal(CursorRefusal::BeyondHead);
        assert(future == AgentRefusal::BeyondHead);
        let ghost changed = fault is WrongIncarnation;
        let result = cursor_refusal(fault);
        assert((result is Incarnation) == changed);
    }

    pub fn check_agent_http(error: AgentRefusal) {
        let missing = agent_http(AgentRefusal::Missing);
        assert(missing == Some(404)); // checks agent_http_rule with check_agent_http in agent_event_errors_keep_the_public_status_code_and_detail
        let invalid = agent_http(AgentRefusal::Query);
        assert(invalid == Some(400));
        let live = agent_http(AgentRefusal::LiveCapacity);
        assert(live.is_none());
        let result = agent_http(error);
        assert(result.is_none() == (error is LiveCapacity || error is LiveUnavailable));
        assert((result == Some(409)) == (error is Incarnation || error is ExternalApprovalCapability));
        assert((result == Some(503)) == (error is Unavailable || error is History));
    }

    pub fn check_denied_frame(live: bool, wake: bool, failed: bool) {
        let denied = denied_frame(false, false, false);
        assert(denied == DeniedFrame::Stop); // checks denied_frame_rule with check_denied_frame in agent_stream_rejects_stale_attachment_and_expiry
        let retry = denied_frame(true, false, true);
        assert(retry == DeniedFrame::Recheck);
        let skip = denied_frame(true, true, false);
        assert(skip == DeniedFrame::Resume);
        let result = denied_frame(live, wake, failed);
        assert((result is Stop) == (!live || (wake && failed)));
        assert((result is Recheck) == (live && !wake));
        assert((result is Resume) == (live && wake && !failed));
    }

    pub fn check_terminal_trace(terminal: Option<(u64,u64)>, observer: Option<u64>) {
        let absent = terminal_trace::<u64, _>(None, Some(2u64));
        assert(absent.is_none());
        let available = terminal_trace(Some((9,3)), Some(2u64));
        assert(available == Some(((9,3),2))); // checks terminal_trace_rule with check_terminal_trace in agent_stream_releases_only_current_fragments
        let original = ([1u8; 32], [2u8; 32]);
        let observed = terminal_trace(Some(original), Some(3u64));
        assert(observed == Some((original, 3)));
        let recorded = terminal_trace(terminal, observer);
        assert(recorded.is_some() == (terminal.is_some() && observer.is_some()));
        if let Some((pair, port)) = recorded {
            assert(terminal == Some(pair) && observer == Some(port));
        }
    }

    pub fn check_agent_problem(error: AgentRefusal) {
        let missing = agent_problem(AgentRefusal::Missing);
        assert(missing.0@ == "agent_not_found"@ && missing.1@ == "The Agent is unavailable to this caller."@); // checks agent_problem_rule with check_agent_problem in agent_event_errors_keep_the_public_status_code_and_detail
        let cursor = agent_problem(AgentRefusal::Cursor);
        assert(cursor.0@ == "invalid_agent_cursor"@ && cursor.1@ == "Supply a valid cursor from this Agent event API."@);
        let public = agent_problem(error);
        if matches!(error, AgentRefusal::Query) {
            assert(public.0@ == "invalid_agent_events_query"@);
        }
        if matches!(error, AgentRefusal::Missing) {
            assert(public.0@ == "agent_not_found"@);
        }
    }

    pub fn check_seen_metadata(left: &[&str], right: &[&str]) {
        let changed = ["a","new"];
        let prior = ["a","old"];
        let accepted = seen_metadata(&prior, &changed);
        proof! { reveal_strlit("old"); reveal_strlit("new"); }
        assert(prior@[1]@ != changed@[1]@);
        assert(!accepted); // checks seen_metadata_rule with check_seen_metadata in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let matching = seen_metadata(&prior, &prior);
        assert(matching);
        let result = seen_metadata(left,right);
        assert(result == (left@.len() == right@.len()
            && forall|i: int| 0 <= i < left@.len() ==> #[trigger] left@[i]@ == right@[i]@));
    }

    pub fn check_seen_reading(
        old: SeenCommand<'_>, old_head: SeenHeader<'_>, new: SeenCommand<'_>, new_head: SeenHeader<'_>,
    ) {
        let empty: [&str; 0] = [];
        let receipt = ResponseReceipt { command: "c", agent: "a", response: None, admitted: "t", order: 1, cursor: 9 };
        let original = SeenCommand {
            receipt, dispatch: None, deferred: None, queue_deadline: "t", status: 1, turn: Some(2),
            observed: Some(9), delivery: None, failure: None, review: false, metadata: &empty,
        };
        let changed = SeenCommand { review: true, ..original };
        let head = SeenHeader { agent: "a", created_at: "t", generation: None, active: None, head: 9 };
        let held = seen_reading(original, head, changed, head);
        assert(!held); // checks seen_reading_rule with check_seen_reading in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let matching = seen_reading(original, head, original, head);
        assert(matching);
        let result = seen_reading(old, old_head, new, new_head);
        if result {
            assert(old.review == new.review && old.turn == new.turn && old.status == new.status);
            assert(old.failure == new.failure && old.observed == new.observed && old.delivery == new.delivery);
            assert(old_head.head == new_head.head && old_head.generation == new_head.generation);
            assert(old_head.active == new_head.active && old_head.agent@ == new_head.agent@);
            assert(old.receipt.command@ == new.receipt.command@ && old.receipt.agent@ == new.receipt.agent@);
            assert(old.metadata@.len() == new.metadata@.len());
        }
    }

    pub fn check_output_cursor(field: Option<Option<(&str, Option<u64>)>>) {
        let invalid = output_cursor(Some(Some(("other", Some(5)))));
        proof! { reveal_strlit("indexed"); reveal_strlit("legacy"); reveal_strlit("other"); }
        assert(invalid == OutputCursor::Invalid); // checks output_cursor_rule with check_output_cursor in response_output_refuses_an_unrelated_cursor
        let offset = output_cursor(Some(Some(("indexed", Some(9)))));
        assert(offset == OutputCursor::Indexed(9));
        let legacy = output_cursor(Some(Some(("legacy", Some(3)))));
        assert(legacy == OutputCursor::Legacy(3));
        let absent = output_cursor(None);
        assert(absent == OutputCursor::Initial);
        let result = output_cursor(field);
        assert((result is Initial) == field.is_none());
        if let OutputCursor::Indexed(n) = result {
            assert(field is Some && field->Some_0 is Some);
            assert(field->Some_0->Some_0.0@ == "indexed"@ && field->Some_0->Some_0.1 == Some(n));
        }
    }

    pub fn check_legacy_output(start: usize, count: usize) {
        let denied = legacy_output(5, 4);
        assert(denied.is_none()); // checks legacy_output_rule with check_legacy_output in response_output_refuses_an_unrelated_cursor
        let end = legacy_output(4, 4);
        assert(end == Some(OutputSpan { next: 4, more: false }));
        let first = legacy_output(0, 4);
        assert(first == Some(OutputSpan { next: 1, more: true }));
        let result = legacy_output(start, count);
        assert(result.is_none() == (start > count));
        if let Some(page) = result {
            assert(page.next == if start == count { count as int } else { start as int + 1 });
            assert(page.more == (page.next < count));
        }
    }

    pub fn check_output_budget(bytes: Option<usize>, limit: usize) {
        let exact = output_budget(Some(100), 2148);
        assert(exact);
        let large = output_budget(Some(101), 2148);
        assert(!large); // checks output_budget_rule with check_output_budget in response_output_refuses_an_unrelated_cursor
        let missing = output_budget(None, 2148);
        assert(!missing);
        let result = output_budget(bytes, limit);
        assert(result == (bytes is Some && bytes->Some_0 as int + 2048 <= limit as int));
    }

    pub fn check_retained_id(id: &[u8]) {
        let short = retained_id(b"retained_a");
        assert(!short);
        let mut sample = [b'0'; 73];
        sample[0] = b'X';
        sample[1] = b'e';
        sample[2] = b't';
        sample[3] = b'a';
        sample[4] = b'i';
        sample[5] = b'n';
        sample[6] = b'e';
        sample[7] = b'd';
        sample[8] = b'_';
        let prefix = retained_id(&sample);
        assert(!prefix); // checks retained_id_rule with check_retained_id in retained_output_rejects_bad_identifiers_and_unbound_cursors
        sample[0] = b'r';
        assert forall|i: int| 9 <= i < 73 implies #[trigger] sample@[i] == b'0' by {}
        let valid = retained_id(&sample);
        assert(valid);
        sample[72] = b'g';
        let wrong = retained_id(&sample);
        assert(sample@[72] == b'g');
        if wrong { assert(48 <= sample@[72] <= 57 || 65 <= sample@[72] <= 70 || 97 <= sample@[72] <= 102); }
        assert(!wrong);
        let result = retained_id(id);
        if result {
            assert(id.len() == 73 && id@[0] == b'r' && id@[8] == b'_');
            assert forall|i: int| 9 <= i < 73 implies
                (48 <= #[trigger] id@[i] <= 57 || 65 <= id@[i] <= 70 || 97 <= id@[i] <= 102) by {}
        }
    }

    pub fn check_retained_page(binding: Option<&u64>, cursor: Option<&str>) {
        let unbound = retained_page::<u64>(None, Some("cursor"));
        assert(!unbound); // checks retained_page_rule with check_retained_page in retained_output_rejects_bad_identifiers_and_unbound_cursors
        let empty = retained_page::<u64>(None, None);
        assert(empty);
        let bound = retained_page(Some(&1u64), Some("cursor"));
        assert(bound);
        let result = retained_page(binding, cursor);
        assert(result == (cursor.is_none() || binding.is_some()));
    }

    pub fn check_response_query(suffix: Option<&str>) {
        let events = response_query(Some("events"));
        assert(events == ResponseQuery::Events); // checks response_query_rule with check_response_query in response_query_dispatch_uses_the_complete_suffix
        let output = response_query(Some("output"));
        assert(output == ResponseQuery::Output);
        let original = response_query(None);
        assert(original == ResponseQuery::Retrieve);
        let result = response_query(suffix);
        assert((result is Output) == (suffix is Some && suffix->Some_0@ == "output"@));
        assert((result is Events) == (suffix is Some && suffix->Some_0@ == "events"@));
    }

    pub fn check_retrieve_query(fields: Option<usize>) {
        let absent = retrieve_query(None);
        assert(!absent); // checks retrieve_query_rule with check_retrieve_query in response_query_dispatch_uses_the_complete_suffix
        let first = retrieve_query(Some(1));
        assert(!first);
        let empty = retrieve_query(Some(0));
        assert(empty);
        let result = retrieve_query(fields);
        assert(result == (fields == Some(0)));
    }

    pub fn check_page_retry(available: bool, observation: Option<&u64>, fault: PageRetryHint<u64>) {
        let release = page_retry::<u64,u64>(true, None, PageRetryHint::SourceAndRelease {
            source: ReadFault::Advanced, release: 7,
        });
        assert(release == PageRetry::Recover(7)); // checks page_retry_rule with check_page_retry in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let exhausted = page_retry::<u64,u64>(false, None, PageRetryHint::Header(7));
        assert(exhausted == PageRetry::Stop);
        let recapture = page_retry::<u64,u64>(true, None, PageRetryHint::Source(ReadFault::Advanced));
        assert(recapture == PageRetry::Recapture);
        let ghost ledger = fault is LedgerUnavailable;
        let result = page_retry(available, observation, fault);
        assert(!available ==> result is Stop);
        assert((result is Resume) == (available && observation.is_some() && ledger));
    }

    pub fn check_diagnostic_delivery(recorded: bool, recovery: Option<&str>) {
        let repeated = diagnostic_delivery(true, Some("retry"));
        assert(repeated == DiagnosticDelivery::Ignore); // checks diagnostic_delivery_rule with check_diagnostic_delivery in response_read_preserves_missing_and_unauthenticated_refusals
        let first = diagnostic_delivery(false, Some("retry"));
        assert(first == DiagnosticDelivery::First);
        let closing = diagnostic_delivery(true, None);
        assert(closing == DiagnosticDelivery::Closing);
        let result = diagnostic_delivery(recorded, recovery);
        assert((result is Closing) == recovery.is_none());
        assert((result is Ignore) == (recorded && recovery.is_some()));
    }

    pub fn check_diagnostic_site(stage: &str, category: &str) {
        proof! { reveal_strlit("source_projection"); reveal_strlit("integrity"); reveal_strlit("other"); }
        let wrong = diagnostic_site("other", "integrity");
        assert(!wrong); // checks diagnostic_site_rule with check_diagnostic_site in response_read_preserves_missing_and_unauthenticated_refusals
        let valid = diagnostic_site("source_projection", "integrity");
        assert(valid);
        let result = diagnostic_site(stage, category);
        assert(result == (stage@ == "source_projection"@ && category@ == "integrity"@));
    }

    pub fn check_diagnostic_cursor(after: Option<u64>) {
        let last = diagnostic_cursor(Some(u64::MAX));
        assert(last == u64::MAX); // checks diagnostic_cursor_rule with check_diagnostic_cursor in responses_paged_replay_refuses_a_cursor_without_a_successor
        let empty = diagnostic_cursor(None);
        assert(empty == 0);
        let next = diagnostic_cursor(Some(3));
        assert(next == 4);
        let result = diagnostic_cursor(after);
        assert((result == 0) == after.is_none());
        if let Some(position) = after {
            assert(result >= position);
            assert(position < u64::MAX ==> result == position + 1);
        }
    }

    pub fn check_diagnostic_method(post: bool) {
        let get = diagnostic_method(false);
        assert(get == "GET"); // checks diagnostic_method_rule with check_diagnostic_method in response_read_preserves_missing_and_unauthenticated_refusals
        let create = diagnostic_method(true);
        assert(create == "POST");
        let result = diagnostic_method(post);
        proof! { reveal_strlit("GET"); reveal_strlit("POST"); }
        assert((result == "POST") == post);
        assert((result == "GET") == !post);
    }

    pub fn check_diagnostic_fields(source: DiagnosticSource) {
        let both = diagnostic_fields(DiagnosticSource::Both("capture_advanced", "forbidden"));
        assert(both.release == Some("forbidden")); // checks diagnostic_fields_rule with check_diagnostic_fields in response_read_preserves_missing_and_unauthenticated_refusals
        assert(both.stage@ == "capture_open"@ && both.category@ == "capture_advanced"@);
        let ordinary = diagnostic_fields(DiagnosticSource::Source("integrity"));
        proof! { reveal_strlit("integrity"); reveal_strlit("capture_advanced"); }
        assert(ordinary.stage@ == "source_projection"@ && ordinary.release.is_none());
        let ghost prior = source;
        let result = diagnostic_fields(source);
        assert(result.release.is_some() == (prior is Both || prior is Release));
        assert(match prior {
            DiagnosticSource::Both(label, release) => result.category@ == label@ && result.release == Some(release),
            DiagnosticSource::Header(label) => result.stage@ == "header_read"@ && result.category@ == label@,
            _ => true,
        });
    }

    pub fn check_page_action(state: PageState) {
        let initial = PageState {
            failed: false, first: true, prepared: true, pending: 1, pagination: true,
            terminal: true, more: false, after: Some(9), last: Some(8),
        };
        let refused = page_action(initial);
        assert(refused == PageAction::InvalidCursor); // checks page_action_rule with check_page_action in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let queued = page_action(PageState { last: Some(9), ..initial });
        assert(queued == PageAction::Frame);
        let limited = page_action(PageState { pending: 0, after: None, ..initial });
        assert(limited == PageAction::Pagination);
        let quiet = page_action(PageState { pending: 0, after: None, terminal: false, pagination: false, ..initial });
        assert(quiet == PageAction::Wait);
        let result = page_action(state);
        assert((result is End) == state.failed);
        let ghost valid = !state.first || !state.prepared || state.after.is_none()
            || (state.last.is_some() && state.after->Some_0 <= state.last->Some_0);
        assert((result is Frame) == (!state.failed && valid && state.pending > 0));
        assert((result is Wait) == (!state.failed && valid && state.pending == 0
            && !state.pagination && !state.terminal && !state.more && (!state.first || state.prepared)));
    }

    pub fn check_page_refusal(opening: bool, after: Option<u64>, fault: PageFault) {
        let refused = page_refusal(true, None, PageFault::SourceCursor);
        assert(!refused); // checks page_refusal_rule with check_page_refusal in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let header = page_refusal(true, Some(2), PageFault::HeaderCursor);
        assert(!header);
        let later = page_refusal(false, None, PageFault::HeaderCursor);
        assert(later);
        let result = page_refusal(opening, after, fault);
        assert(result == if opening { fault is SourceCursor && after.is_some() } else { !(fault is Other) });
    }

    pub fn check_page_reaches(next: u64, sequence: Option<u64>) {
        let first = page_reaches(3, Some(3));
        assert(first); // checks page_reaches_rule with check_page_reaches in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let stale = page_reaches(3, Some(2));
        assert(!stale);
        let missing = page_reaches(0, None);
        assert(!missing);
        let result = page_reaches(next, sequence);
        assert(result == (sequence.is_some() && sequence->Some_0 >= next));
    }

    pub fn check_page_bounded(observation: Option<&u64>, durable: bool) {
        let recovered = page_bounded::<u64>(None, true);
        assert(recovered); // checks page_bounded_rule with check_page_bounded in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let legacy = page_bounded::<u64>(None, false);
        assert(!legacy);
        let result = page_bounded(observation, durable);
        assert(result == (observation.is_some() || durable));
    }

    pub fn check_indexed_offset(cursor: &OutputCursor, index: Option<&u64>) {
        let beyond = indexed_offset::<u64>(&OutputCursor::Indexed(1), None);
        assert(beyond == IndexedOffset::Invalid); // checks indexed_offset_rule with check_indexed_offset in response_output_refuses_an_unrelated_cursor
        let empty = indexed_offset::<u64>(&OutputCursor::Initial, None);
        assert(empty == IndexedOffset::Empty);
        let some = indexed_offset(&OutputCursor::Indexed(1), Some(&9u64));
        assert(some == IndexedOffset::Read(1));
        let result = indexed_offset(cursor, index);
        assert((result is Empty) == (index.is_none() && (cursor is Initial || matches!(cursor, OutputCursor::Indexed(0)))));
        assert(cursor is Legacy ==> result is Invalid);
    }

    pub fn check_legacy_offset(cursor: &OutputCursor) {
        let wrong = legacy_offset(&OutputCursor::Indexed(0));
        assert(wrong.is_none()); // checks legacy_offset_rule with check_legacy_offset in response_output_refuses_an_unrelated_cursor
        let correct = legacy_offset(&OutputCursor::Legacy(5));
        assert(correct == Some(5));
        let result = legacy_offset(cursor);
        assert(result.is_some() == (cursor is Initial || cursor is Legacy));
        assert(cursor is Initial ==> result == Some(0));
        if let OutputCursor::Legacy(n) = cursor { assert(result == Some(*n)); }
    }

    pub fn check_retained_cursor(field: Option<Option<(&[u8], Option<usize>)>>) {
        let missing = retained_cursor(Some(None));
        assert(!missing); // checks retained_cursor_rule with check_retained_cursor in retained_output_rejects_bad_identifiers_and_unbound_cursors
        let empty = retained_cursor(None);
        assert(empty);
        let short = retained_cursor(Some(Some((b"retained_a", Some(0)))));
        assert(!short);
        let result = retained_cursor(field);
        if result && field.is_some() {
            assert(field->Some_0 is Some && field->Some_0->Some_0.1 is Some);
            assert(field->Some_0->Some_0.0@.len() == 73);
        }
    }

    pub fn check_command_problem(fault: CommandFault<u64, u8>) {
        let exhausted = command_problem::<u64,u8>(CommandFault::OwnerBudget(37));
        assert(exhausted == CommandProblem::OwnerBudget(37)); // checks command_problem_rule with check_command_problem in response_admission_distinguishes_funding_and_conflict
        let denied = command_problem::<u64,u8>(CommandFault::Revoked);
        assert(denied == CommandProblem::Revoked);
        let rejected = command_problem::<u64,u8>(CommandFault::LedgerRejected);
        assert(rejected == CommandProblem::Rejected);
        let conflict = command_problem::<u64,u8>(CommandFault::LedgerStale);
        assert(conflict == CommandProblem::Conflict);
        let missing = command_problem::<u64,u8>(CommandFault::MembershipMissing);
        assert(missing == CommandProblem::Missing);
        let result = command_problem(fault);
        assert((result is Forbidden) == (fault is AccessForbidden || fault is AccessUnsafeShare));
        assert((result is Conflict) == (fault is LedgerConflict || fault is LedgerAborted || fault is LedgerStale));
        assert((result is Unavailable) == (fault is LedgerOther || fault is AuthorityUnavailable
            || fault is AccessRevalidate || fault is StoreConflict || fault is StoreCorrupt
            || fault is StoreUnavailable || fault is MembershipUnavailable || fault is AccountDeletion || fault is AccessOther));
        if let CommandProblem::Budget(reason) = result { assert(fault == CommandFault::Budget(reason)); }
        if let CommandProblem::Funding(reason) = result { assert(fault == CommandFault::InputFunding(reason)); }
    }

    pub fn check_queued_problem(fault: CommandFault<u64,u8>) {
        let funding = queued_problem::<u64,u8>(CommandFault::InputFunding(2));
        assert(funding == QueuedProblem::Forward); // checks queued_problem_rule with check_queued_problem in queued_response_refusals_distinguish_conflict_and_missing
        let conflict = queued_problem::<u64,u8>(CommandFault::LedgerRejected);
        assert(conflict == QueuedProblem::Conflict);
        let invalid = queued_problem::<u64,u8>(CommandFault::InputCapacity);
        assert(invalid == QueuedProblem::Invalid);
        let result = queued_problem(fault);
        assert((result is Conflict) == (fault is LedgerRejected || fault is LedgerConflict || fault is LedgerAborted || fault is LedgerStale));
        assert((result is Invalid) == (fault is LedgerInvalid || fault is InputCapacity || fault is InputPaused || fault is InputOther));
    }

    pub fn check_command_evidence(fault: CommandEvidence) {
        let revoked = command_evidence(CommandEvidence::Revoked);
        assert(revoked@ == "command_authority_revoked"@); // checks command_evidence_rule with check_command_evidence in response_admission_distinguishes_funding_and_conflict
        let unavailable = command_evidence(CommandEvidence::StoreUnavailable);
        assert(unavailable@ == "resource_store_unavailable"@);
        let result = command_evidence(fault);
        if let CommandEvidence::Ledger(code) = fault { assert(result@ == code@); }
        if let CommandEvidence::Revalidation = fault { assert(result@ == "revalidation_required"@); }
        if let CommandEvidence::MembershipUnavailable = fault { assert(result@ == "membership_unavailable"@); }
    }

    pub fn check_funding_response(fault: FundingFault) {
        let denied = funding_response(FundingFault::Forbidden);
        assert(denied == FundingResponse::Forbidden); // checks funding_response_rule with check_funding_response in response_admission_distinguishes_funding_and_conflict
        let unknown = funding_response(FundingFault::NoReservation);
        assert(unknown == FundingResponse::Final);
        let result = funding_response(fault);
        assert((result is Final) == !(fault is Forbidden));
    }

    pub fn check_queue_response(operation: QueueOperation, fault: QueueFault<u64>) {
        let cancel = queue_response::<u64>(QueueOperation::Cancellation, QueueFault::OwnerRequired);
        assert(cancel == QueueResponse::OwnerHandoff); // checks queue_response_rule with check_queue_response in queued_response_refusals_distinguish_conflict_and_missing
        let edit = queue_response::<u64>(QueueOperation::Edit, QueueFault::OwnerRequired);
        assert(edit == QueueResponse::Unavailable);
        let response = queue_response(operation, fault);
        assert((response is OwnerHandoff) == (operation is Cancellation && fault is OwnerRequired));
        if let QueueFault::Admission(cause) = fault { assert(response == QueueResponse::Admission(cause)); }
        assert((response is NotAdmitted) == (fault is NotAdmitted));
    }

    pub fn check_context_status(status: u16) {
        let denied = context_status(403);
        assert(denied.1@ == "authority_refusal"@); // checks context_status_rule with check_context_status in event_context_distinguishes_missing_and_non_binding_credentials
        let missing = context_status(404);
        assert(missing.1@ == "not_found"@);
        let complete = context_status(299);
        assert(complete.0@ == "completed"@);
        let result = context_status(status);
        assert(200 <= status <= 299 ==> result.0@ == "completed"@ && result.1@ == "retained"@);
        assert(status == 401 || status == 403 ==> result.1@ == "authority_refusal"@);
    }

    pub fn check_context_setup(setup: ContextSetup<u64>) {
        let missing = context_setup::<u64>(ContextSetup::Absent);
        assert(missing.1@ == "absent"@); // checks context_setup_rule with check_context_setup in event_context_distinguishes_missing_and_non_binding_credentials
        let denied = context_setup::<u64>(ContextSetup::Forbidden);
        assert(denied.1@ == "authority_refusal"@);
        let result = context_setup(setup);
        assert(setup is Found ==> result.0@ == "completed"@ && result.1@ == "retained"@);
        assert(setup is Failed ==> result.0@ == "error"@ && result.1@ == "unavailable"@);
    }

    pub fn check_context_reason(outcome: &str, reason: &'static str) {
        let start = context_reason("started", "private");
        assert(start@ == "none"@); // checks context_reason_rule with check_context_reason in event_context_distinguishes_missing_and_non_binding_credentials
        proof! { reveal_strlit("started"); reveal_strlit("completed"); }
        let complete = context_reason("completed", "retained");
        assert(complete@ == "retained"@);
        let result = context_reason(outcome, reason);
        assert(outcome@ != "started"@ ==> result@ == reason@);
    }

    pub fn check_indexed_window(index: Option<u64>, terminal: bool, next: u64) {
        let result = indexed_window(Some(3), true, 5);
        assert(result == Some(IndexedWindow { last: 5, read: IndexedRead::Terminal })); // checks indexed_window_rule with check_indexed_window in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let first = indexed_window(None, false, 0);
        assert(first == Some(IndexedWindow { last: 0, read: IndexedRead::Opening { count: 1, more: false } }));
        let middle = indexed_window(Some(3), false, 2);
        assert(middle == Some(IndexedWindow { last: 4, read: IndexedRead::Output(0) }));
        let beyond = indexed_window(Some(3), true, 7);
        assert(beyond.is_none());
        let window = indexed_window(index, terminal, next);
        if let Some(page) = window {
            assert(next as int <= page.last as int + 1);
            assert((page.read is Terminal) == (terminal && next == page.last));
            if let IndexedRead::Output(n) = page.read {
                assert(index.is_some() && n < index->Some_0 && next == n + 2);
            }
        }
    }

    pub fn check_indexed_charge(used: usize, size: usize, limit: usize) {
        let split = indexed_charge(9, 2, 10);
        assert(split == IndexedCharge::Next); // checks indexed_charge_rule with check_indexed_charge in response_output_refuses_an_unrelated_cursor
        let full = indexed_charge(9, 1, 10);
        assert(full == IndexedCharge::Include(10));
        let alone = indexed_charge(0, 11, 10);
        assert(alone == IndexedCharge::TooLarge);
        let result = indexed_charge(used, size, limit);
        assert((result is Include) == (used as int + size as int <= limit as int));
        assert((result is TooLarge) == (size > limit));
    }

    pub fn check_indexed_more(sequence: Option<u64>, last: u64) {
        let at_end = indexed_more(Some(8), 8);
        assert(!at_end); // checks indexed_more_rule with check_indexed_more in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let next = indexed_more(Some(7), 8);
        assert(next);
        let result = indexed_more(sequence, last);
        assert(result == (sequence.is_some() && sequence->Some_0 < last));
    }

    pub fn check_indexed_seek(offset: u64, total: u64) {
        let at_end = indexed_seek(5, 5);
        assert(at_end); // checks indexed_seek_rule with check_indexed_seek in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let beyond = indexed_seek(6, 5);
        assert(!beyond);
        let result = indexed_seek(offset, total);
        assert(result == (offset <= total));
    }

    pub fn check_indexed_midpoint(low: u64, high: u64) {
        let midpoint = indexed_midpoint(u64::MAX - 1, u64::MAX);
        assert(midpoint == Some((u64::MAX - 1) as u64)); // checks indexed_midpoint_rule with check_indexed_midpoint in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let empty = indexed_midpoint(3, 3);
        assert(empty.is_none());
        let result = indexed_midpoint(low, high);
        assert(result.is_some() == (low < high));
        if let Some(point) = result {
            assert(low <= point < high);
            assert(2 * (point - low) <= high - low && high - low <= 2 * (point - low) + 1);
        }
    }

    pub fn check_indexed_probe(low: u64, high: u64, point: u64, offset: u64, count: u64) {
        let right = indexed_probe(3, 10, 6, 3, 3);
        assert(right == Some((7, 10))); // checks indexed_probe_rule with check_indexed_probe in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let left = indexed_probe(3, 10, 6, 3, 4);
        assert(left == Some((3, 6)));
        let outside = indexed_probe(3, 10, 10, 3, 4);
        assert(outside.is_none());
        let result = indexed_probe(low, high, point, offset, count);
        if let Some((start, end)) = result {
            assert(low <= start <= end <= high && end - start < high - low);
            assert(count <= offset ==> start > point);
            assert(count > offset ==> end == point);
        }
    }

    pub fn check_indexed_messages(messages: u64, bytes: u32) {
        let count = indexed_messages(7, 1);
        assert(count == Some(8)); // checks indexed_messages_rule with check_indexed_messages in response_output_refuses_an_unrelated_cursor
        let closed = indexed_messages(7, 0);
        assert(closed == Some(7));
        let overflow = indexed_messages(u64::MAX, 1);
        assert(overflow.is_none());
        let result = indexed_messages(messages, bytes);
        assert(result.is_none() == (bytes != 0 && messages == u64::MAX));
        if let Some(n) = result { assert(n == messages + if bytes == 0 { 0int } else { 1int }); }
    }

    pub fn check_hidden_row(before: u64, after: u64, total: u64) {
        let last = hidden_row(1, 1, 1);
        assert(last == HiddenRow::VerifyAndFinish); // checks hidden_row_rule with check_hidden_row in response_output_refuses_an_unrelated_cursor
        let next = hidden_row(1, 1, 2);
        assert(next == HiddenRow::VerifyAndSeek);
        let result = hidden_row(before, after, total);
        assert((result is Visible) == (after > before));
        assert((result is VerifyAndFinish) == (before >= after && before == total));
    }

    pub fn check_indexed_message(ordinal: u64, observed: Option<u64>, after: u64) {
        let wrong = indexed_message(1, Some(1), 3);
        assert(!wrong); // checks indexed_message_rule with check_indexed_message in response_output_refuses_an_unrelated_cursor
        let right = indexed_message(1, Some(1), 2);
        assert(right);
        let result = indexed_message(ordinal, observed, after);
        assert(result == (observed == Some(ordinal) && after == ordinal + 1));
    }

    pub fn check_message_seek(ordinal: u64, observed: Option<u64>, after: u64) {
        let wrong = message_seek(1, Some(1), 1);
        assert(!wrong); // checks message_seek_rule with check_message_seek in response_output_refuses_an_unrelated_cursor
        let right = message_seek(1, Some(1), 3);
        assert(right);
        let result = message_seek(ordinal, observed, after);
        assert(result == (observed == Some(ordinal) && after > ordinal));
    }

    pub fn check_change_seek(includes_tools: bool, deltas: u64, before: u64, after: u64) {
        let hidden = change_seek(false, 1, 4, 4);
        assert(!hidden); // checks change_seek_rule with check_change_seek in response_output_refuses_an_unrelated_cursor
        let next = change_seek(true, 1, 4, 4);
        assert(next);
        let result = change_seek(includes_tools, deltas, before, after);
        assert(result == (includes_tools && deltas != 0 && before == after));
    }

    pub fn check_change_read(includes_tools: bool, tool: Option<&u64>, before: u64, after: u64) {
        let hidden = change_read(false, Some(&1u64), 2, 3);
        assert(hidden == ChangeRead::ValidateTool); // checks change_read_rule with check_change_read in response_output_refuses_an_unrelated_cursor
        let visible = change_read(true, Some(&1u64), 2, 3);
        assert(visible == ChangeRead::Include);
        let result = change_read(includes_tools, tool, before, after);
        assert((result is ValidateTool) == (!includes_tools && tool.is_some()));
        assert((result is Include) == ((tool.is_none() || includes_tools) && before < after));
    }

    pub fn check_indexed_advance(from: u64, next: u64, more: bool) {
        let stale = indexed_advance(7, 7, true);
        assert(stale is Err); // checks indexed_advance_rule with check_indexed_advance in response_output_refuses_an_unrelated_cursor
        let end = indexed_advance(7, 7, false);
        assert(end == Ok(None));
        let result = indexed_advance(from, next, more);
        assert((result is Err) == (more && next <= from));
        assert((result == Ok(Some(next))) == (more && next > from));
    }

    pub fn check_indexed_bytes(bytes: usize, size: usize, limit: usize) {
        let over = indexed_bytes(5, 4, 9);
        assert(over == Ok(None)); // checks indexed_bytes_rule with check_indexed_bytes in response_output_refuses_an_unrelated_cursor
        let exact = indexed_bytes(5, 4, 10);
        assert(exact == Ok(Some(10)));
        let overflow = indexed_bytes(usize::MAX, 0, usize::MAX);
        assert(overflow is Err);
        let result = indexed_bytes(bytes, size, limit);
        assert((result is Err) == (bytes as int + size as int + 1 > usize::MAX as int));
        if let Ok(Some(n)) = result { assert(n == bytes + size + 1 && n <= limit); }
    }

    pub fn check_indexed_tool_changed(old: IndexedTool<'_>, new: IndexedTool<'_>) {
        let initial = IndexedTool { call: "call", turn: 5, item: 2, start: 1, output: None, terminal: None };
        let changed = indexed_tool_changed(initial, IndexedTool { output: Some(8), ..initial });
        assert(changed); // checks indexed_tool_changed_rule with check_indexed_tool_changed in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let same = indexed_tool_changed(initial, initial);
        assert(!same);
        let result = indexed_tool_changed(old, new);
        if !result {
            assert(old.call@ == new.call@ && old.turn == new.turn && old.item == new.item);
            assert(old.start == new.start && old.output == new.output && old.terminal == new.terminal);
        }
    }

    pub fn check_indexed_tool_start(start: u64, source: u64) {
        let start_change = indexed_tool_start(3, 3);
        assert(start_change); // checks indexed_tool_start_rule with check_indexed_tool_start in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let terminal = indexed_tool_start(3, 5);
        assert(!terminal);
        let result = indexed_tool_start(start, source);
        assert(result == (start == source));
    }

    pub fn check_indexed_tool_cut(start: u64, terminal: Option<u64>, source: u64, count: usize) {
        let missing = indexed_tool_cut(1, Some(3), 3, 1);
        assert(missing.is_none()); // checks indexed_tool_cut_rule with check_indexed_tool_cut in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let opening = indexed_tool_cut(1, Some(3), 1, 2);
        assert(opening == Some(0));
        let complete = indexed_tool_cut(1, Some(3), 3, 2);
        assert(complete == Some(2));
        let result = indexed_tool_cut(start, terminal, source, count);
        assert((result == Some(0)) == (start == source));
        assert((result == Some(2)) == (start != source && terminal == Some(source) && count >= 2));
    }

    pub fn check_indexed_events(before: u64, after: u64, projected: usize) {
        let short = indexed_events(9, 12, 2);
        assert(!short); // checks indexed_events_rule with check_indexed_events in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let exact = indexed_events(9, 12, 3);
        assert(exact);
        let result = indexed_events(before, after, projected);
        assert(result == (after as int - before as int == projected as int));
    }

    pub fn check_indexed_frame_number(before: u64, offset: usize) {
        let first = indexed_frame_number(0, 0);
        assert(first == Some(2)); // checks indexed_frame_number_rule with check_indexed_frame_number in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let overflow = indexed_frame_number(u64::MAX, 0);
        assert(overflow.is_none());
        let result = indexed_frame_number(before, offset);
        if let Some(n) = result { assert(n as int - before as int == 2 + offset as int); }
        assert(result.is_some() == (before as int + offset as int + 2 <= u64::MAX as int));
    }

    pub fn check_indexed_final_item(original: u64, recovered: u64, bytes: u32) {
        let wrong = indexed_final_item(4, 5, 7);
        assert(!wrong); // checks indexed_final_item_rule with check_indexed_final_item in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let closed = indexed_final_item(5, 5, 0);
        assert(!closed);
        let result = indexed_final_item(original, recovered, bytes);
        assert(result == (original == recovered && bytes != 0));
    }

    pub fn check_visible_ordinal(tools: bool, item: u64, message: u64) {
        let hidden = visible_ordinal(false, 9, 4);
        assert(hidden == 4); // checks visible_ordinal_rule with check_visible_ordinal in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let visible = visible_ordinal(true, 9, 4);
        assert(visible == 9);
        let result = visible_ordinal(tools, item, message);
        assert(result == if tools { item } else { message });
    }

    pub fn check_indexed_unique(count: usize) {
        let duplicate = indexed_unique(2);
        assert(!duplicate); // checks indexed_unique_rule with check_indexed_unique in response_output_refuses_an_unrelated_cursor
        let unique = indexed_unique(1);
        assert(unique);
        let result = indexed_unique(count);
        assert(result == (count == 1));
    }

    pub fn check_indexed_metadata(model: Option<&u64>, legacy: bool, lost: u64, terminal: Option<u64>) {
        let gap = indexed_metadata::<u64>(None, false, 7, Some(10));
        assert(gap.lost == Some(7)); // checks indexed_metadata_rule with check_indexed_metadata in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        assert(gap.unknown_model);
        let active = indexed_metadata::<u64>(None, true, 7, None);
        assert(!active.unknown_model && active.lost.is_none());
        let result = indexed_metadata(model, legacy, lost, terminal);
        assert(result.unknown_model == (model.is_none() && !legacy));
        assert((result.lost == Some(lost)) == (lost > 0 && terminal.is_some()));
    }

    pub fn check_indexed_delta(before: u64, after: u64) {
        let unchanged = indexed_delta(9, 9);
        assert(!unchanged); // checks indexed_delta_rule with check_indexed_delta in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let added = indexed_delta(9, 10);
        assert(added);
        let result = indexed_delta(before, after);
        assert(result == (before < after));
    }

    pub fn check_indexed_start(offset: u32) {
        let first = indexed_start(0);
        assert(first); // checks indexed_start_rule with check_indexed_start in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let later = indexed_start(1);
        assert(!later);
        let result = indexed_start(offset);
        assert(result == (offset == 0));
    }

    pub fn check_indexed_terminal(bytes: Option<usize>, limit: usize) {
        let last = indexed_terminal(Some(7), 7);
        assert(last); // checks indexed_terminal_rule with check_indexed_terminal in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let oversized = indexed_terminal(Some(8), 7);
        assert(!oversized);
        let absent = indexed_terminal(None, 7);
        assert(!absent);
        let result = indexed_terminal(bytes, limit);
        assert(result == (bytes.is_some() && bytes->Some_0 <= limit));
    }

    pub fn check_indexed_kind(status: IndexedStatus) {
        let failed = indexed_kind(IndexedStatus::Failed);
        assert(failed@ == "response.failed"@); // checks indexed_kind_rule with check_indexed_kind in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let complete = indexed_kind(IndexedStatus::Completed);
        assert(complete@ == "response.completed"@);
        let result = indexed_kind(status);
        assert(status is Incomplete ==> result@ == "response.incomplete"@);
    }

    pub fn check_output_delta(offset: u32, position: Option<usize>) {
        let first = output_delta(0, Some(4));
        assert(first == OutputDelta::Open); // checks output_delta_rule with check_output_delta in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let orphan = output_delta(1, None);
        assert(orphan == OutputDelta::Ignore);
        let result = output_delta(offset, position);
        assert((result is Open) == (offset == 0));
        if let Some(index) = position { assert(offset != 0 ==> result == OutputDelta::Append(index)); }
    }

    pub fn check_tool_open(existing: Option<&usize>) {
        let repeat = tool_open(Some(&4usize));
        assert(!repeat); // checks tool_open_rule with check_tool_open in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let initial = tool_open(None);
        assert(initial);
        let result = tool_open(existing);
        assert(result == existing.is_none());
    }

    pub fn check_tool_closure(current: &str, updated: &str) {
        proof! { reveal_strlit("in_progress"); reveal_strlit("completed"); reveal_strlit("failed"); }
        let duplicate = tool_closure("completed", "failed");
        assert(duplicate.is_none()); // checks tool_closure_rule with check_tool_closure in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let completed = tool_closure("in_progress", "completed");
        assert(completed.is_some() && completed->Some_0.kind@ == "response.mcp_call.completed"@);
        let result = tool_closure(current, updated);
        assert(result.is_some() == (current@ == "in_progress"@ && (updated@ == "completed"@ || updated@ == "failed"@)));
        if let Some(event) = result { assert(event.status@ == updated@); }
    }

    pub fn check_message_finish(position: Option<usize>, text: &str) {
        let existing = message_finish(Some(1), "text");
        assert(existing == MessageFinish::Close(1)); // checks message_finish_rule with check_message_finish in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let empty = message_finish(None, "");
        proof! { reveal_strlit(""); }
        assert(empty == MessageFinish::Standalone { delta: false });
        let result = message_finish(position, text);
        assert((result is Close) == position.is_some());
        if let MessageFinish::Standalone { delta } = result { assert(delta == (text@.len() != 0)); }
    }

    pub fn check_conversation_item(row: ConversationRow, turn: u64, index: usize) {
        let assistant = conversation_item(ConversationRow::Agent, 3, 2);
        assert(assistant == ConversationItem::Assistant { turn: 3, index: 2 }); // checks conversation_item_rule with check_conversation_item in before_returns_the_nearest_preceding_items_in_traversal_order
        let reset = conversation_item(ConversationRow::Turn(8), 3, 2);
        assert(reset == ConversationItem::Reset(8));
        let result = conversation_item(row, turn, index);
        assert((result is User) == (row is Owner));
        assert((result is Skip) == (row is Other));
        assert((result is Assistant) == (row is Agent));
    }

    pub fn check_projection_origin(agent: &str, observed: &str, id: Option<&u64>, date: Option<u64>) {
        proof! { reveal_strlit("a"); reveal_strlit("b"); }
        let wrong = projection_origin("a", "b", Some(&4u64), Some(1));
        assert(wrong.is_none()); // checks projection_origin_rule with check_projection_origin in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let right = projection_origin("a", "a", Some(&4u64), Some(1));
        assert(right == Some((&4u64, 1)));
        let result = projection_origin(agent, observed, id, date);
        assert(result.is_some() == (agent@ == observed@ && id.is_some() && date.is_some()));
    }

    pub fn check_projection_turn(turn: u64, sequence: u64, declared: Option<u64>) {
        let wrong = projection_turn(1, 2, Some(1));
        assert(!wrong); // checks projection_turn_rule with check_projection_turn in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let current = projection_turn(1, 1, Some(1));
        assert(current);
        let result = projection_turn(turn, sequence, declared);
        assert(result == (declared == Some(turn) && sequence == turn));
    }

    pub fn check_turn_effect(turn: u64, active: bool, lost: u64, evidence: TurnEvidence) {
        let stale = turn_effect(4, true, 0, TurnEvidence::Completed(5));
        assert(stale == TurnEffect::Ignore); // checks turn_effect_rule with check_turn_effect in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let stopped = turn_effect(4, false, 0, TurnEvidence::Started);
        assert(stopped == TurnEffect::Stop);
        let overflow = turn_effect(4, true, u64::MAX, TurnEvidence::Gap(1));
        assert(overflow == TurnEffect::Gap(u64::MAX));
        let result = turn_effect(turn, active, lost, evidence);
        assert((result is Stop) == (evidence is Started));
        assert((result is Failed) == (evidence == TurnEvidence::Failed(turn)));
        if let TurnEffect::Gap(frames) = result { assert(active && frames >= lost); }
    }

    pub fn check_turn_loss(active: bool, lost: u64) {
        let present = turn_loss(false, 3);
        assert(present == Some(3)); // checks turn_loss_rule with check_turn_loss in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let live = turn_loss(true, 3);
        assert(live.is_none());
        let result = turn_loss(active, lost);
        assert(result.is_some() == (!active && lost != 0));
        if let Some(n) = result { assert(n == lost); }
    }

    pub fn check_deferred_projection(expected: Option<&str>, terminal: bool, evidence: DeferredEvidence<'_>) {
        let matching = DeferredEvidence {
            prewrite: Some((9, "now")), at: "now", sequence: 10, detail: Some("detail"),
            class: "input_authority_unavailable_before_write",
        };
        let closed = deferred_projection(Some("detail"), true, matching);
        assert(!closed); // checks deferred_projection_rule with check_deferred_projection in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let accepted = deferred_projection(Some("detail"), false, matching);
        assert(accepted);
        let distant = deferred_projection(Some("detail"), false, DeferredEvidence { sequence: 11, ..matching });
        assert(!distant);
        let result = deferred_projection(expected, terminal, evidence);
        if result {
            assert(!terminal && expected.is_some() && evidence.prewrite.is_some() && evidence.detail.is_some());
            assert(evidence.prewrite->Some_0.0 as int + 1 == evidence.sequence);
            assert(evidence.prewrite->Some_0.1@ == evidence.at@);
        }
    }

    pub fn check_projected_status(status: RecordedStatus) {
        let waiting = projected_status(RecordedStatus::WaitingAction);
        assert(waiting is InProgress); // checks projected_status_rule with check_projected_status in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let cancelled = projected_status(RecordedStatus::Cancelled);
        assert(cancelled is Incomplete);
        let projected = projected_status(status);
        assert((projected is InProgress) == (status is WaitingAction || status is InProgress));
        assert((projected is Incomplete) == (status is Cancelled));
    }

    pub fn check_projected_terminal(status: IndexedStatus) {
        let waiting = projected_terminal(IndexedStatus::InProgress);
        assert(!waiting); // checks projected_terminal_rule with check_projected_terminal in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let cancelled = projected_terminal(IndexedStatus::Incomplete);
        assert(cancelled);
        let terminal = projected_terminal(status);
        assert(terminal == (status is Completed || status is Failed || status is Incomplete));
    }

    pub fn check_projected_failure(code: ProjectedFailure) {
        let denied = projected_failure(ProjectedFailure::CredentialSetupRequired);
        assert(denied@ == "agent_command_execution_failed"@); // checks projected_failure_rule with check_projected_failure in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let timeout = projected_failure(ProjectedFailure::SandboxReviveTimeout);
        assert(timeout@ == "sandbox_revive_timeout"@);
        let result = projected_failure(code);
        assert(code is ConnectionsRequired ==> result@ == "agent_command_execution_failed"@);
        assert(code is AuthorityRevoked ==> result@ == "agent_command_authority_revoked"@);
    }

    pub fn check_projected_guidance(code: ProjectedFailure, capacity: &'static str, budget: Option<&'static str>) {
        let full = projected_guidance(ProjectedFailure::SessionCapacityUnavailable, "capacity", None);
        assert(full@ == "capacity"@); // checks projected_guidance_rule with check_projected_guidance in response_replay_numbers_durable_frames_but_not_future_cursor_errors
        let funds = projected_guidance(ProjectedFailure::TurnBudgetExhausted, "capacity", Some("budget"));
        assert(funds@ == "budget"@);
        let result = projected_guidance(code, capacity, budget);
        assert(code is SessionCapacityUnavailable ==> result@ == capacity@);
        if let Some(message) = budget { assert(!(code is SessionCapacityUnavailable) ==> result@ == message@); }
    }

    pub fn check_control_problem(failure: ControlFailure<u64,u8>) {
        let pending = control_problem::<u64,u8>(ControlFailure::ExternalApproval);
        assert(pending == ControlProblem::ExternalApproval); // checks control_problem_rule with check_control_problem in control_routes_keep_credential_and_query_precedence
        let busy = control_problem::<u64,u8>(ControlFailure::Busy);
        assert(busy == ControlProblem::Busy);
        let funds = control_problem::<u64,u8>(ControlFailure::Command(CommandFault::InputFunding(3)));
        assert(funds == ControlProblem::Forward);
        let result = control_problem(failure);
        assert((result is Busy) == (failure is Busy));
        assert((result is ExternalApproval) == (failure is ExternalApproval));
        if let ControlFailure::Command(error) = failure {
            assert((result is Conflict) == (error is LedgerRejected || error is LedgerConflict || error is LedgerStale || error is LedgerAborted));
        }
    }

    pub fn check_cancel_conceal(status: u16) {
        let hidden = cancel_conceal(403);
        assert(hidden); // checks cancel_conceal_rule with check_cancel_conceal in sdk_cancel_requires_a_visible_response
        let retry = cancel_conceal(503);
        assert(!retry);
        let result = cancel_conceal(status);
        assert(result == (status == 403));
    }

    pub fn check_capabilities_access(caller: Option<&u64>) {
        let anonymous = capabilities_access::<u64>(None);
        assert(!anonymous); // checks capabilities_access_rule with check_capabilities_access in capabilities_require_authenticated_access
        let current = capabilities_access(Some(&1u64));
        assert(current);
        let result = capabilities_access(caller);
        assert(result == caller.is_some());
    }

    pub fn check_control_status(failure: ProjectedFailure) {
        let timed = control_status(ProjectedFailure::SandboxReviveTimeout);
        assert(timed is RuntimeUnavailable); // checks control_status_rule with check_control_status in response_admission_distinguishes_funding_and_conflict
        let exhausted = control_status(ProjectedFailure::OwnerBudgetExhausted);
        assert(exhausted is ExecutionFailed);
        let result = control_status(failure);
        assert((result is RuntimeUnavailable) == (failure is RuntimeUnavailable || failure is SandboxReviveTimeout));
        assert((result is ExecutionFailed) == (failure is ExecutionFailed || failure is OwnerBudgetExhausted
            || failure is TurnBudgetExhausted || failure is BudgetUnavailable || failure is PlatformBudgetExhausted
            || failure is SessionCapacityUnavailable));
    }

    pub fn check_targeted_reply(value: TargetedFailure<u64>) {
        let stale = targeted_reply::<u64>(TargetedFailure::Stale);
        assert(stale == TargetedReply::NotAdmitted); // checks targeted_reply_rule with check_targeted_reply in control_routes_keep_credential_and_query_precedence
        let unsupported = targeted_reply::<u64>(TargetedFailure::Capability);
        assert(unsupported == TargetedReply::Unsupported);
        let original = targeted_reply(TargetedFailure::Admission(7u64));
        assert(original == TargetedReply::Admission(7));
        let result = targeted_reply(value);
        assert((result is Unsupported) == (value is Capability));
        assert((result is NotAdmitted) == (value is Stale));
        if let TargetedFailure::Admission(error) = value { assert(result == TargetedReply::Admission(error)); }
    }

    pub fn check_run_props(props: Option<&[&str]>) {
        let prohibited = run_props(None);
        assert(!prohibited); // checks run_props_rule with check_run_props in agui_run_rejects_non_profile_fields_before_admission
        let allowed = run_props(Some(&["answerContext"]));
        assert(allowed);
        let result = run_props(props);
        if let Some(keys) = props {
            assert(result ==> keys@.len() <= 1);
            assert(result && keys@.len() == 1 ==> keys@[0]@ == "answerContext"@);
        }
    }

    pub fn check_run_user(roles: &[&str]) {
        let messages = ["user", "user"];
        let last = run_user(&messages);
        assert(messages@[1]@ == "user"@);
        assert(last is Some);
        assert(last->Some_0 < 2);
        assert(last == Some(1)); // checks run_user_rule with check_run_user in agui_run_rejects_non_profile_fields_before_admission
        let result = run_user(roles);
        if let Some(index) = result {
            assert(index < roles.len() && roles@[index as int]@ == "user"@);
            assert forall|j: int| index < j < roles@.len() implies #[trigger] roles@[j]@ != "user"@ by {}
        }
    }

    pub fn check_run_input(id: Option<&str>, answers: usize, prompt: Option<&str>) {
        let duplicate = run_input(None, 2, Some("user"));
        assert(duplicate == RunInput::Invalid); // checks run_input_rule with check_run_input in agui_run_rejects_non_profile_fields_before_admission
        let approval = run_input(None, 1, None);
        assert(approval == RunInput::Approval);
        let empty = run_input(None, 0, None);
        assert(empty == RunInput::Missing);
        let oversized = run_input(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), 1, None);
        proof! {
            reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
            is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
            assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@.len() == 129);
        }
        assert(oversized == RunInput::Invalid);
        let result = run_input(id, answers, prompt);
        assert(answers > 1 ==> result is Invalid);
        assert(id is Some && id->Some_0.spec_bytes().len() > 128 ==> result is Invalid);
        if let RunInput::Message(text) = result { assert(answers == 0 && prompt == Some(text)); }
    }

    pub fn check_run_approval(status: Option<&str>, decision: Option<&str>) {
        proof! { reveal_strlit("resolved"); reveal_strlit("allow"); reveal_strlit("abort"); }
        let unresolved = run_approval(None, Some("allow"));
        assert(unresolved == RunApproval::Deny); // checks run_approval_rule with check_run_approval in agui_run_rejects_non_profile_fields_before_admission
        let explicit = run_approval(Some("resolved"), Some("abort"));
        assert(explicit == RunApproval::Abort);
        let result = run_approval(status, decision);
        assert((result is Allow) == (status is Some && status->Some_0@ == "resolved"@
            && decision is Some && decision->Some_0@ == "allow"@));
    }

    pub fn check_run_watch(command: RunCommand) {
        let approval = run_watch(RunCommand::Approval);
        assert(approval == RunWatch::AuthorizedApproval); // checks run_watch_rule with check_run_watch in agui_run_rejects_non_profile_fields_before_admission
        let message = run_watch(RunCommand::Message);
        assert(message == RunWatch::Message);
        let result = run_watch(command);
        assert((result is AuthorizedApproval) == (command is Approval));
        assert((result is Message) == (command is Message));
    }

    pub fn check_run_cursor(command: RunCommand, turn: u64, operation: u64) {
        let message = run_cursor(RunCommand::Message, 4, 9);
        assert(message == 3); // checks run_cursor_rule with check_run_cursor in agui_replay_checks_the_selected_run_boundary
        let approval = run_cursor(RunCommand::Approval, 4, 9);
        assert(approval == 9);
        let result = run_cursor(command, turn, operation);
        assert(command is Message && turn > 0 ==> result == turn - 1);
        assert(!(command is Message) ==> result == operation);
    }

    pub fn check_run_receipt(command: RunCommand) {
        let approval = run_receipt(RunCommand::Approval);
        assert(!approval); // checks run_receipt_rule with check_run_receipt in agui_run_rejects_non_profile_fields_before_admission
        let message = run_receipt(RunCommand::Message);
        assert(message);
        let result = run_receipt(command);
        assert(result == (command is Message));
    }

    pub fn check_run_receipt_key(header: Option<&u64>) {
        let missing = run_receipt_key::<u64>(None);
        assert(!missing); // checks run_receipt_key_rule with check_run_receipt_key in agui_run_rejects_non_profile_fields_before_admission
        let result = run_receipt_key(header);
        assert(result == header.is_some());
    }

    pub fn check_run_authority_lost(fault: RunReadFailure) {
        let conflict = run_authority_lost(RunReadFailure::StoreConflict);
        assert(conflict); // checks run_authority_lost_rule with check_run_authority_lost in agui_replay_refresh_checks_the_original_head
        let unavailable = run_authority_lost(RunReadFailure::Other);
        assert(!unavailable);
        let result = run_authority_lost(fault);
        assert(result == !(fault is Other));
    }

    pub fn check_agui_tool_start(status: &str) {
        let done = agui_tool_start("completed");
        assert(done); // checks agui_tool_start_rule with check_agui_tool_start in agui_replay_never_enters_another_turn
        let running = agui_tool_start("running");
        proof! { reveal_strlit("running"); reveal_strlit("failed"); reveal_strlit("completed"); }
        assert(!running);
        let result = agui_tool_start(status);
        assert(result == (status@ == "completed"@ || status@ == "failed"@));
    }

    pub fn check_agui_title(source: &str) {
        let owner = agui_title("owner_override");
        assert(owner@ == "/ownerTitle"@); // checks agui_title_rule with check_agui_title in agui_replay_never_enters_another_turn
        let result = agui_title(source);
        assert(source@ != "owner_override"@ ==> result@ == "/title"@);
    }

    pub fn check_agui_ending(kind: AguiEnding) {
        let approval = agui_ending(AguiEnding::Approval);
        assert(approval); // checks agui_ending_rule with check_agui_ending in agui_replay_checks_the_selected_run_boundary
        let ongoing = agui_ending(AguiEnding::Other);
        assert(!ongoing);
        let result = agui_ending(kind);
        assert(result == !(kind is Other));
    }

    pub fn check_agui_live_kind(kind: AguiLiveKind) {
        let thought = agui_live_kind(AguiLiveKind::Thought);
        assert(thought@ == "REASONING_MESSAGE_CONTENT"@); // checks agui_live_kind_rule with check_agui_live_kind in agui_replay_refresh_checks_the_original_head
        let result = agui_live_kind(kind);
        assert(kind is Message ==> result@ == "TEXT_MESSAGE_CONTENT"@);
    }

    pub fn check_agui_frame_position(count: usize, sequence: u64) {
        let last = agui_frame_position(4, 3);
        assert(last == Some((3,3))); // checks agui_frame_position_rule with check_agui_frame_position in agui_replay_keeps_unicode_text_before_the_next_turn
        let empty = agui_frame_position(0, 3);
        assert(empty.is_none());
        let result = agui_frame_position(count, sequence);
        assert(result.is_some() == (count > 0));
        if let Some((slot, id)) = result { assert(slot == count - 1 && id == sequence); }
    }

    pub fn check_agui_features(live: bool) {
        let disabled = agui_features(false);
        assert(disabled == (false, false)); // checks agui_features_rule with check_agui_features in agui_run_rejects_non_profile_fields_before_admission
        let result = agui_features(live);
        assert(result.0 == result.1 && result.0 == live);
    }

    pub fn check_legacy_read(stream: Option<bool>, start: Option<u64>, include: Option<&str>, id: Option<u64>, paged: Option<bool>, after: Option<u64>) {
        let invalid = legacy_read(Some(false), None, None, None::<u64>, None, Some(0));
        assert(invalid == LegacyRead::Query); // checks legacy_read_rule with check_legacy_read in responses_v1_retrieve_checks_options_before_identity_and_output_cursor
        let missing = legacy_read(None, None, None, None::<u64>, None, Some(0));
        assert(missing == LegacyRead::Missing);
        let unpaged = legacy_read(None, None, None, Some(3u64), None, Some(1));
        assert(unpaged == LegacyRead::Cursor);
        let initial = legacy_read(None, None, None, Some(3u64), Some(true), None);
        assert(initial == LegacyRead::Page(3, 0));
        let result = legacy_read(stream, start, include, id, paged, after);
        if let LegacyRead::Page(value, from) = result {
            assert(id == Some(value) && paged == Some(true) && from == after.unwrap_or(0));
        }
    }

    pub fn check_legacy_caller(subject: &str, capabilities: &[u8], observed: &str, grants: &[u8]) {
        let first = [1u8, 2u8];
        let second = [1u8, 3u8];
        let changed = legacy_caller("a", &first, "a", &second);
        assert(first@[1] != second@[1]);
        assert(!changed); // checks legacy_caller_rule with check_legacy_caller in responses_v1_retrieve_refuses_a_changed_resource_caller
        let result = legacy_caller(subject, capabilities, observed, grants);
        assert(result ==> capabilities@.len() == grants@.len() && subject@ == observed@);
        assert forall|i: int| 0 <= i < capabilities@.len() && result implies #[trigger] capabilities@[i] == grants@[i] by {}
    }

    pub fn check_legacy_source(agent: &str, turn: u64, seen: &str, declared: Option<u64>) {
        let wrong = legacy_source("a", 3, "a", Some(4));
        assert(!wrong); // checks legacy_source_rule with check_legacy_source in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_source(agent, turn, seen, declared);
        assert(result ==> agent@ == seen@ && declared == Some(turn));
    }

    pub fn check_legacy_message_page(from: u64, messages: u64, limit: u16) {
        let oversized = legacy_message_page(1, 2, 9);
        assert(oversized.is_none()); // checks legacy_message_page_rule with check_legacy_message_page in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let last = legacy_message_page(u64::MAX, u64::MAX, 1);
        assert(last == Some(u64::MAX));
        let result = legacy_message_page(from, messages, limit);
        if let Some(end) = result {
            assert(from <= end <= messages && end <= from + 1);
        }
    }

    pub fn check_legacy_suffix(index: usize) {
        let first = legacy_suffix(0);
        assert(first.is_none()); // checks legacy_suffix_rule with check_legacy_suffix in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_suffix(index);
        assert(index > 0 ==> result == Some(index));
    }

    pub fn check_legacy_turn_visible(next: Option<usize>, active: bool) {
        let hidden = legacy_turn_visible(Some(4), true);
        assert(!hidden); // checks legacy_turn_visible_rule with check_legacy_turn_visible in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_turn_visible(next, active);
        assert(result == (!active || next is None));
    }

    pub fn check_legacy_priority(key: &str) {
        let first = legacy_priority("instructions");
        assert(first == 0); // checks legacy_priority_rule with check_legacy_priority in responses_v1_prioritizes_unsupported_fields_and_owned_metadata
        let allowed = legacy_priority("conversation");
        assert(allowed == 9);
        let result = legacy_priority(key);
        assert(result <= 9);
        assert(key@ == "tools"@ ==> result == 2);
    }

    pub fn check_legacy_field(keys: &[&str]) {
        proof! { reveal_strlit("include"); reveal_strlit("instructions"); }
        let fields = ["include", "instructions"];
        let first = legacy_field(&fields);
        assert(fields@ =~= seq!["include", "instructions"]);
        assert(fields@[1]@ == "instructions"@);
        let lower = legacy_priority(fields[0]);
        let higher = legacy_priority(fields[1]);
        assert(lower == 7 && higher == 0);
        assert(first == Some((1,0))); // checks legacy_field_rule with check_legacy_field in responses_v1_prioritizes_unsupported_fields_and_owned_metadata
        let result = legacy_field(keys);
        if let Some((index, rank)) = result {
            assert(index < keys.len() && rank < 9);
            assert(keys@[index as int]@ == "instructions"@ ==> rank == 0);
        }
    }

    pub fn check_legacy_previous(conversation: &str, supplied: Option<Option<(&str,u64)>>) {
        let wrong = legacy_previous("a", Some(Some(("b", 5))));
        proof! { reveal_strlit("a"); reveal_strlit("b"); }
        assert(wrong is Err); // checks legacy_previous_rule with check_legacy_previous in responses_v1_rejects_a_foreign_previous_response_before_submission
        let accepted = legacy_previous("a", Some(Some(("a", 5))));
        assert(accepted == Ok(Some(5)));
        let result = legacy_previous(conversation, supplied);
        if let Ok(Some(turn)) = result {
            assert(supplied is Some && supplied->Some_0 is Some);
            assert(supplied->Some_0->Some_0.0@ == conversation@ && supplied->Some_0->Some_0.1 == turn);
        }
    }

    pub fn check_legacy_override(key: &str, id: &str) {
        proof! { reveal_strlit("sandbox"); reveal_strlit("workspace"); reveal_strlit("agent_profile"); reveal_strlit("other"); }
        let large = legacy_override("other", "id");
        assert(!large); // checks legacy_override_rule with check_legacy_override in responses_v1_prioritizes_unsupported_fields_and_owned_metadata
        let result = legacy_override(key, id);
        assert(result ==> id.spec_bytes().len() <= 128);
        assert(result ==> key@ == "sandbox"@ || key@ == "workspace"@ || key@ == "agent_profile"@);
    }

    pub fn check_legacy_tool(row: LegacyToolRow, slot: Option<&usize>) {
        let report = legacy_tool(LegacyToolRow::Report, None);
        assert(report == LegacyToolAction::Ignore); // checks legacy_tool_rule with check_legacy_tool in responses_v1_items_keep_tool_updates_in_their_turn
        let update = legacy_tool(LegacyToolRow::Update, None);
        assert(update == LegacyToolAction::Create);
        let result = legacy_tool(row, slot);
        if let Some(index) = slot {
            assert(result == LegacyToolAction::Patch(*index));
        }
        assert((result is Create) == (slot is None && row is Update));
    }

    pub fn check_legacy_annotations(role: &str) {
        proof! { reveal_strlit("user"); reveal_strlit("assistant"); }
        let owner = legacy_annotations("user");
        assert(!owner); // checks legacy_annotations_rule with check_legacy_annotations in responses_v1_items_keep_tool_updates_in_their_turn
        let agent = legacy_annotations("assistant");
        assert(agent);
        let result = legacy_annotations(role);
        assert(result == (role@ == "assistant"@));
    }

    pub fn check_legacy_options(stream: Option<Option<bool>>, model: Option<Option<&str>>, store: Option<Option<bool>>) {
        let missing = legacy_options(None, Some(None), Some(Some(false)));
        assert(missing == Err(ResponseOptionRefusal::Stream)); // checks legacy_options_rule with check_legacy_options in responses_v1_rejects_stream_model_and_store_in_that_order
        let valid = legacy_options(Some(Some(true)), Some(Some("")), None);
        assert(valid is Ok);
        let result = legacy_options(stream, model, store);
        assert(result is Ok ==> stream == Some(Some(true)) && model != Some(None)
            && (store is None || store == Some(Some(true))));
    }

    pub fn check_legacy_input(decoded: DecodedResponseInput<'_>) {
        proof! { reveal_strlit(""); reveal_strlit("hello"); }
        let empty = legacy_input(DecodedResponseInput::Text(""));
        assert(empty.is_none()); // checks legacy_input_rule with check_legacy_input in responses_v1_validates_decoded_user_input_before_stream_options
        let good = legacy_input(DecodedResponseInput::Text("hello"));
        assert(good == Some("hello"));
        let result = legacy_input(decoded);
        if let Some(text) = result {
            assert(text@.len() > 0);
            if let DecodedResponseInput::Messages { count, first } = decoded {
                assert(count == 1 && first is Some);
            }
        }
    }

    pub fn check_legacy_feed(count: usize, pagination: bool, ended: bool) {
        let ready = legacy_feed(1, true, true);
        assert(ready == LegacyFeed::Deliver); // checks legacy_feed_rule with check_legacy_feed in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let stop = legacy_feed(0, true, true);
        assert(stop == LegacyFeed::Pagination);
        let result = legacy_feed(count, pagination, ended);
        assert((result is Deliver) == (count > 0));
        assert(result is Poll ==> !pagination && !ended);
    }

    pub fn check_legacy_stream_row(turn: u64, cursor: u64, seq: u64, start: Option<u64>, message: bool) {
        let old = legacy_stream_row(3, 4, 4, None, true);
        assert(old == LegacyStreamRow::Count); // checks legacy_stream_row_rule with check_legacy_stream_row in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let later = legacy_stream_row(3, 4, 5, Some(5), false);
        assert(later == LegacyStreamRow::Stop);
        let result = legacy_stream_row(turn, cursor, seq, start, message);
        assert(result is Message ==> seq > cursor && seq >= turn && message);
        assert(result is Deliver ==> seq > cursor && seq >= turn && !message);
    }

    pub fn check_legacy_fragment(header: LiveHeader<'_>, turn: u64, source: LiveSource<'_>) {
        let head = LiveHeader { agent: "a", generation: Some(1), turn: Some(3), head: 8, committed: 5 };
        let future = LiveSource { agent: "a", generation: 2, turn: 3, after: 9, kind: LiveKind::Message };
        let refused = legacy_fragment(head, 3, future);
        assert(refused == AguiFragment::Ignore); // checks legacy_fragment_rule with check_legacy_fragment in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_fragment(header, turn, source);
        assert(result is Hold ==> header.generation == Some(source.generation) && source.after > header.head);
        assert(result is Publish ==> source.turn == turn && source.after <= header.head);
    }

    pub fn check_legacy_chunk(bytes: &[u8], used: usize, limit: usize) {
        let text = [97u8, 195u8, 164u8];
        let prefix = legacy_chunk(&text, 0, 2);
        assert(text@[0] == 97 && text@[1] == 195 && text@[2] == 164);
        assert(text_boundary(text@, 1));
        assert(!text_boundary(text@, 2));
        assert(prefix == 1); // checks legacy_chunk_rule with check_legacy_chunk in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_chunk(bytes, used, limit);
        assert(result <= bytes.len());
        assert(used >= limit ==> result == 0);
    }

    pub fn check_legacy_live_slot(announced: bool, ordinal: usize, count: usize, live: usize, next: usize) {
        let same = legacy_live_slot(true, 1, 1, 4, 7);
        assert(same == (true, 4)); // checks legacy_live_slot_rule with check_legacy_live_slot in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_live_slot(announced, ordinal, count, live, next);
        assert(result.0 ==> announced && ordinal == count && result.1 == live);
        assert(!result.0 ==> result.1 == next);
    }

    pub fn check_legacy_delta(text: &[u8], prior: &[u8]) {
        let current = [97u8, 98u8];
        let original = [97u8];
        let suffix = legacy_delta(&current, &original);
        assert(current@[0] == original@[0]);
        assert(suffix == Some(1)); // checks legacy_delta_rule with check_legacy_delta in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_delta(text, prior);
        assert(result is Some ==> result->Some_0 == prior.len() && prior.len() < text.len());
    }

    pub fn check_legacy_opening(announced: bool) {
        let repeated = legacy_opening(true);
        assert(repeated.is_none()); // checks legacy_opening_rule with check_legacy_opening in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let first = legacy_opening(false);
        assert(first is Some);
        assert(first->Some_0.0@ == "response.created"@);
        assert(first->Some_0.1@ == "response.in_progress"@);
        let result = legacy_opening(announced);
        assert(result.is_some() == !announced);
    }

    pub fn check_legacy_next(indexed: bool, tools: Option<usize>, frames: Option<usize>, pagination: bool, more: bool, status: IndexedStatus) {
        let too_large = legacy_next(true, Some(4194305), Some(1), false, false, IndexedStatus::Completed);
        assert(too_large == LegacyNext::Overflow); // checks legacy_next_rule with check_legacy_next in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let pending = legacy_next(true, Some(0), Some(512), true, false, IndexedStatus::Completed);
        assert(pending == LegacyNext::PendingError);
        let final_page = legacy_next(true, Some(4194304), Some(25165824), false, false, IndexedStatus::Completed);
        assert(final_page == LegacyNext::Terminal);
        let result = legacy_next(indexed, tools, frames, pagination, more, status);
        assert(result is Live ==> !more && !pagination);
        assert(result is Terminal ==> !more && !pagination);
    }

    pub fn check_legacy_poll(indexed: bool, pending: usize, more: bool, quiet: usize) {
        let eighth = legacy_poll(true, 0, true, 7);
        assert(eighth == LegacyPoll::Yield); // checks legacy_poll_rule with check_legacy_poll in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_poll(indexed, pending, more, quiet);
        assert(result is Yield ==> pending == 0 && more && quiet == 7);
    }

    pub fn check_legacy_page_cursor(before: u64, observed: u64, visible: usize) {
        let hidden = legacy_page_cursor(4, 8, 0);
        assert(hidden == 8); // checks legacy_page_cursor_rule with check_legacy_page_cursor in responses_v1_retrieve_keeps_original_turn_and_output_ids
        let result = legacy_page_cursor(before, observed, visible);
        assert(visible > 0 ==> result == before);
    }
}
