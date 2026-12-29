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
use cma_api_conversation::{decimal_value, parse_decimal, parse_decimal_bytes, response_id_fields};
use std::cmp::Ordering;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {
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

    pub fn check_decoded_user_message() {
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

    pub fn check_agui_position() {
        let result = agui_query_position(Some(15), Some(13), Some(3));
        assert(result == Some((15, Some(13)))); // checks agui_position with check_agui_position in agui_refuses_conflicting_replay_positions
        let conflict = agui_query_position(Some(16), Some(13), Some(3));
        assert(conflict.is_none());
        let overflow = agui_query_position(None, Some(2), Some(u64::MAX));
        assert(overflow.is_none());
    }

    pub fn check_agui_reconnect() {
        let result = agui_reconnect_position(15, Some(13), Some(12));
        assert(result == Some(12)); // checks agui_resume with check_agui_reconnect in agui_refuses_conflicting_replay_positions
        let before_turn = agui_reconnect_position(15, Some(13), Some(11));
        assert(before_turn.is_none());
    }

    pub fn check_event_cursor() {
        let result = event_cursor(Some(20), 10, false);
        assert(result == Err(CursorRefusal::WrongIncarnation)); // checks event_cursor_rule with check_event_cursor in agent_event_refuses_a_foreign_cursor_before_its_bound
        let malformed = event_cursor(None, 10, false);
        assert(malformed == Err(CursorRefusal::Malformed));
        let at_head = event_cursor(Some(10), 10, true);
        assert(at_head == Ok(10));
    }

    pub fn check_page_cursor() {
        let result = page_cursor(Some(20), Some(20), 10, true);
        assert(result == Err(CursorRefusal::Malformed)); // checks page_cursor_rule with check_page_cursor in agent_page_refuses_reversed_range_before_its_bound
        let wrong_incarnation = page_cursor(Some(20), Some(20), 10, false);
        assert(wrong_incarnation == Err(CursorRefusal::WrongIncarnation));
        let at_head = page_cursor(Some(9), Some(10), 10, true);
        assert(at_head == Ok((10, 9)));
    }

    pub fn check_page_coordinates() {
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
    }

    pub fn check_incarnation() {
        let result = valid_incarnation(&[b'f'; 64]);
        assert(result); // checks incarnation_rule with check_incarnation in agent_event_refuses_an_uppercase_incarnation
        let letters: [u8; 64] = [b'F'; 64];
        let uppercase = valid_incarnation(&letters);
        assert(letters@[0] == 70);
        assert(!uppercase);
        let short = valid_incarnation(&[b'f'; 63]);
        assert(!short);
    }

    pub fn check_responses_replay() {
        let refusal = responses_replay_cursor(Err(()), ReplayHeader::Multiple);
        assert(refusal == Err(ReplayRefusal::Query)); // checks responses_replay_rule with check_responses_replay in responses_replay_preserves_typed_refusal_order
        let conflict = responses_replay_cursor(Ok(Some(9)), ReplayHeader::Sequence(10));
        assert(conflict == Err(ReplayRefusal::Disagreement));
        let accepted = responses_replay_cursor(Ok(Some(10)), ReplayHeader::Sequence(10));
        assert(accepted == Ok(Some(10)));
    }

    pub fn check_event_coordinates() {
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
    }

    pub fn check_coordinate_separator() {
        let bytes = [b'2', b'.', b'1', b'.', b'0'];
        let first = coordinate_separator(&bytes);
        assert(first == Some(1)); // checks coordinate_separator_rule with check_coordinate_separator in agent_page_refuses_reversed_range_before_its_bound
        let missing = coordinate_separator(&[b'2']);
        assert(missing.is_none());
    }

    pub fn check_equal_cursor_bytes() {
        let different = equal_cursor_bytes(&[b'a', b'b'], &[b'b', b'b']);
        assert(!different); // checks equal_cursor_bytes_rule with check_equal_cursor_bytes in agent_event_refuses_a_foreign_cursor_before_its_bound
        let identical = equal_cursor_bytes(&[b'a', b'b'], &[b'a', b'b']);
        assert(identical);
        let different_length = equal_cursor_bytes(&[b'a', b'b'], &[b'a']);
        assert(!different_length);
    }

    pub fn check_cursor_shape() {
        let incarnation = [b'a'; 64];
        assert forall|i: int| 0 <= i < incarnation@.len() implies #[trigger] incarnation@[i] == b'a' by {}
        let boundary = cursor_shape_matches(128, true, &incarnation);
        assert(boundary); // checks cursor_shape_rule with check_cursor_shape in agent_event_refuses_an_uppercase_incarnation
        let oversized = cursor_shape_matches(129, true, &incarnation);
        assert(!oversized);
        let prefix = cursor_shape_matches(128, false, &incarnation);
        assert(!prefix);
    }

    pub fn check_event_query() {
        let fits = event_query_fits(1024);
        assert(fits); // checks event_query_rule with check_event_query in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = event_query_fits(1025);
        assert(!too_many);
    }

    pub fn check_snapshot_limit() {
        let limit = snapshot_limit(Some(200));
        assert(limit == Some(200)); // checks snapshot_limit_rule with check_snapshot_limit in agent_event_query_and_snapshot_limit_are_bounded
        let too_many = snapshot_limit(Some(201));
        assert(too_many.is_none());
        let zero = snapshot_limit(Some(0));
        assert(zero.is_none());
    }

    pub fn check_tail_query() {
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
    }

    pub fn check_initial_paged_replay() {
        let full = initial_paged_replay(Some(u64::MAX));
        assert(full.is_none()); // checks initial_paged_replay_rule with check_initial_paged_replay in responses_paged_replay_refuses_a_cursor_without_a_successor
        let last = initial_paged_replay(Some(u64::MAX - 1));
        assert(last == Some(u64::MAX));
        let first = initial_paged_replay(None);
        assert(first == Some(0));
    }

    pub fn check_launch_step() {
        let duplicate = launch_step(7, true, 7);
        assert(duplicate.is_none()); // checks launch_step_rule with check_launch_step in agui_launch_replay_refuses_unordered_rows
        let foreign = launch_step(7, false, 8);
        assert(foreign.is_none());
        let after_gap = launch_step(7, true, 10);
        assert(after_gap == Some(10));
    }

    pub fn check_decimal_cursor() {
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
    }

    pub fn check_decimal_string() {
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
    }

    pub fn check_percent_encoding() {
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
    }

    pub fn check_response_id_fields() {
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

    pub fn check_binding_service(binding_credential: bool, service: Option<u64>) {
        let direct = binding_service(false, Some(17u64));
        assert(direct == Ok(None)); // checks binding_service_rule with check_binding_service in binding_aliases_and_agent_ids_share_receipts_and_conceal_foreign_conversations
        let bound = binding_service(true, Some(17u64));
        assert(bound == Ok(Some(17)));
        let unavailable = binding_service::<u64>(true, None);
        assert(unavailable == Err(BindingServiceUnavailable));

        let selected = binding_service(binding_credential, service);
        assert(selected.is_err() == (binding_credential && service.is_none()));
        assert((selected == Ok(None)) == !binding_credential);
        if binding_credential && service.is_some() {
            assert(selected == Ok(service));
        }
    }

    pub fn check_binding_resolution(
        subject: &str, owner_subject: &str, same_authorization: bool,
        generation: u64, expected: Option<u64>, requested: u64, event: Option<u64>,
    ) {
        proof! {
            reveal_strlit("owner");
            reveal_strlit("other");
        }
        let owner = StoredBindingOwner { subject: "owner", generation: 7 };
        let foreign = binding_resolution(
            BindingCaller { subject: "other", same_authorization: true },
            owner, Some(7), 23u64, Some(91u64),
        );
        assert(foreign.is_err());
        let stale = binding_resolution(
            BindingCaller { subject: "owner", same_authorization: true },
            StoredBindingOwner { subject: "owner", generation: 7 }, Some(6), 23u64, Some(91u64),
        );
        assert(stale.is_err());
        let different_authority = binding_resolution(
            BindingCaller { subject: "owner", same_authorization: false },
            StoredBindingOwner { subject: "owner", generation: 7 }, Some(7), 23u64, Some(91u64),
        );
        assert(different_authority.is_err());
        let exact = binding_resolution(
            BindingCaller { subject: "owner", same_authorization: true },
            StoredBindingOwner { subject: "owner", generation: 7 }, Some(7), 23u64, Some(91u64),
        );
        assert(exact == Ok(BindingResolution::ResolveThenBind(23, 91))); // checks binding_resolution_rule with check_binding_resolution in binding_aliases_and_agent_ids_share_receipts_and_conceal_foreign_conversations
        let direct = binding_resolution::<u64, u64>(
            BindingCaller { subject: "owner", same_authorization: true },
            StoredBindingOwner { subject: "owner", generation: 7 }, None, 23, None,
        );
        assert(direct == Ok(BindingResolution::Resolve(23)));

        let plan = binding_resolution(
            BindingCaller { subject, same_authorization },
            StoredBindingOwner { subject: owner_subject, generation },
            expected, requested, event,
        );
        assert(plan.is_ok() == (subject@ == owner_subject@ && same_authorization
            && (expected.is_none() || expected == Some(generation))));
        if plan.is_ok() {
            if let Some(original) = event {
                assert(plan == Ok(BindingResolution::ResolveThenBind(requested, original)));
            } else {
                assert(plan == Ok(BindingResolution::Resolve(requested)));
            }
        }
    }

    pub fn check_fragment_release() {
        let changed = decide_fragment_release(true, (Some(1), Some(3)), (Some(2), Some(3)));
        assert(changed == FragmentRelease::Defer { catch_up: true }); // checks live_release_rule with check_fragment_release in runtime_race_gaps_stale_fragments_after_durable_catchup
        let completed = decide_fragment_release(false, (Some(2), Some(3)), (Some(2), None));
        assert(completed == FragmentRelease::Defer { catch_up: false });
        let unchanged = decide_fragment_release(true, (None, None), (None, None));
        assert(unchanged == FragmentRelease::Deliver);
    }

    pub fn check_indexed_text_delta() {
        let shifted = indexed_text_delta_matches(3, 2, (1, 4), (2, 5));
        assert(!shifted); // checks indexed_text_delta_rule with check_indexed_text_delta in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let wrong_end = indexed_text_delta_matches(4, 2, (1, 4), (2, 5));
        assert(!wrong_end);
        let exact = indexed_text_delta_matches(4, 2, (1, 4), (2, 6));
        assert(exact);
    }

    pub fn check_indexed_tool_position() {
        let different_ordinal = indexed_tool_position_matches((7, 2), (7, 3));
        assert(!different_ordinal); // checks tool_position_rule with check_indexed_tool_position in invalid_tool_references_cannot_change_current_output_or_replay
        let different_start = indexed_tool_position_matches((7, 2), (8, 2));
        assert(!different_start);
        let same = indexed_tool_position_matches((7, 2), (7, 2));
        assert(same);
    }

    pub fn check_external_approval_projection() {
        let unnegotiated = external_approval_projection(false, true, ApprovalEvent::Requested);
        assert(unnegotiated == ApprovalProjection::Refuse); // checks approval_projection_rule with check_external_approval_projection in external_wait_snapshot_and_sse_require_acknowledged_capability
        let reader = external_approval_projection(true, false, ApprovalEvent::Requested);
        assert(reader == ApprovalProjection::ClearInbox);
        let reviewer = external_approval_projection(true, true, ApprovalEvent::Requested);
        assert(reviewer == ApprovalProjection::ShowInbox);
        let resolved = external_approval_projection(false, false, ApprovalEvent::Resolved);
        assert(resolved == ApprovalProjection::Refuse);
    }

    pub fn check_indexed_final_text() {
        let shortened = indexed_final_text(5, 6, (1, 1), (2, 2));
        assert(shortened.is_none()); // checks indexed_final_text_rule with check_indexed_final_text in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let exact = indexed_final_text(6, 6, (1, 1), (2, 2));
        assert(exact == Some(FinalText::CloseOpen));
        let empty = indexed_final_text(0, 0, (1, 1), (2, 1));
        assert(empty == Some(FinalText::Standalone));
    }

    pub fn check_event_context_key(present: bool, caller: u64, binding_credential: bool) {
        let other = require_event_context_key(EventContextCaller::Authenticated {
            caller: 7u64, binding_credential: false,
        });
        assert(other == Err(EventContextKeyRefusal::BindingRequired)); // checks event_context_key_rule with check_event_context_key in event_context_distinguishes_missing_and_non_binding_credentials
        let missing = require_event_context_key::<u64>(EventContextCaller::Missing);
        assert(missing == Err(EventContextKeyRefusal::Unauthenticated));
        let binding = require_event_context_key(EventContextCaller::Authenticated {
            caller: 7u64, binding_credential: true,
        });
        assert(binding == Ok(7));

        let input = if present {
            EventContextCaller::Authenticated { caller, binding_credential }
        } else {
            EventContextCaller::Missing
        };
        let access = require_event_context_key(input);
        assert((access == Ok(caller)) == (present && binding_credential));
        assert((access == Err(EventContextKeyRefusal::Unauthenticated)) == !present);
        assert((access == Err(EventContextKeyRefusal::BindingRequired)) == (present && !binding_credential));
    }

    pub fn check_event_context_version() {
        let wrong = event_context_versions_match(1, Some(2));
        assert(!wrong); // checks event_context_version_rule with check_event_context_version in event_context_requires_integer_schema_version_one_at_both_levels
        let omitted = event_context_versions_match(1, None);
        assert(!omitted);
        let old = event_context_versions_match(2, Some(1));
        assert(!old);
        let accepted = event_context_versions_match(1, Some(1));
        assert(accepted);
    }

    pub fn check_launch_page() {
        let duplicate = [(true, 2u64), (true, 2u64)];
        assert(duplicate@ == seq![(true, 2u64), (true, 2u64)]);
        let matched = launch_page_matches(&duplicate, 1, 2);
        assert(!matched); // checks launch_page_rule with check_launch_page in agui_launch_replay_refuses_unordered_rows
        let exact = [(true, 2u64), (true, 5u64)];
        assert forall|i: int| 0 <= i < exact@.len() implies exact@[i].0 && exact@[i].1 > (if i == 0 { 1 } else { exact@[i-1].1 }) by {
            assert(exact@ == seq![(true, 2u64), (true, 5u64)]);
        }
        let matched = launch_page_matches(&exact, 1, 2);
        assert(matched);
        let oversized = launch_page_matches(&exact, 1, 1);
        assert(!oversized);
    }

    pub fn check_launch_cursor_source() {
        let resumed = launch_cursor_source(Some(5), Some(6));
        assert(resumed == 5); // checks launch_cursor_source_rule with check_launch_cursor_source in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let query = launch_cursor_source(None, Some(6));
        assert(query == 6);
    }

    pub fn check_launch_page_limit() {
        let maximum = launch_page_limit(Some(200), 200);
        assert(maximum == Some(200)); // checks launch_page_limit_rule with check_launch_page_limit in agui_launch_replay_prefers_the_header_and_respects_the_page_limit
        let oversized = launch_page_limit(Some(201), 200);
        assert(oversized.is_none());
        let zero = launch_page_limit(Some(0), 200);
        assert(zero.is_none());
    }

    pub fn check_launch_id() {
        let short = launch_id_fits(&[b'l', b'c', b'h', b'_']);
        assert(!short); // checks launch_id_rule with check_launch_id in invalid_launch_identifiers_are_refused_before_the_store_read
        let invalid = launch_id_fits(&[b'l', b'c', b'h', b'_', b'.']);
        assert(!invalid);
        let accepted = [b'l', b'c', b'h', b'_', b'A'];
        assert(accepted@.take(4) =~= seq![b'l', b'c', b'h', b'_']);
        let valid = launch_id_fits(&accepted);
        assert(valid);
    }

    pub fn check_decoded_query_field() {
        let duplicate = decoded_query_field_valid(true, true);
        assert(!duplicate); // checks query_field_rule with check_decoded_query_field in agent_event_query_and_snapshot_limit_are_bounded
        let unknown = decoded_query_field_valid(false, false);
        assert(!unknown);
        let first = decoded_query_field_valid(true, false);
        assert(first);
    }

    pub fn check_replay_boolean() {
        let exact = parse_replay_boolean("false");
        assert(exact == Some(false)); // checks boolean_query_rule with check_replay_boolean in agent_event_query_refuses_invalid_follow_and_conflicting_cursor_sources
        let numeric = parse_replay_boolean("0");
        proof! { reveal_strlit("0"); reveal_strlit("true"); reveal_strlit("false"); }
        assert(numeric.is_none());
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

    pub fn check_response_options() {
        let missing_stream = response_options(false, false, false);
        assert(missing_stream == Err(ResponseOptionRefusal::Stream)); // checks response_options_rule with check_response_options in responses_v1_rejects_stream_model_and_store_in_that_order
        let invalid_model = response_options(true, false, false);
        assert(invalid_model == Err(ResponseOptionRefusal::Model));
        let refusal = response_options(true, true, false);
        assert(refusal == Err(ResponseOptionRefusal::Store));
        let accepted = response_options(true, true, true);
        assert(accepted.is_ok());
    }

    pub fn check_indexed_text_source() {
        let future = indexed_text_source(5, 4, true);
        assert(future.is_none()); // checks indexed_text_source_rule with check_indexed_text_source in committed_text_is_visible_while_open_and_every_resume_keeps_its_event_ids
        let finalized = indexed_text_source(3, 4, true);
        assert(finalized == Some(IndexedTextSource::Finalized(3)));
        let open = indexed_text_source(4, 4, true);
        assert(open == Some(IndexedTextSource::Open));
        let empty = indexed_text_source(4, 4, false);
        assert(empty.is_none());
    }

    pub fn check_frame_release_check() {
        let expired = frame_release_check(true, true, true);
        assert(expired == ReleaseCheck::Expired); // checks release_check_rule with check_frame_release_check in authorization_deadline_preempts_a_long_fallback_and_buffered_batch
        let fragment = frame_release_check(false, true, true);
        assert(fragment == ReleaseCheck::Fragment);
        let durable = frame_release_check(true, false, false);
        assert(durable == ReleaseCheck::Durable);
    }

    pub fn check_fragment_release_check() {
        let observing = fragment_release_check(false, true, true);
        assert(observing == FragmentCheck::CurrentHeader); // checks fragment_check_rule with check_fragment_release_check in runtime_race_gaps_stale_fragments_after_durable_catchup
        let fresh = fragment_release_check(true, false, false);
        assert(fresh == FragmentCheck::StoredHeader);
        let standing = fragment_release_check(false, false, true);
        assert(standing == FragmentCheck::Standing);
    }

    pub fn check_historical_model_name() {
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
    }

    pub fn check_historical_model_step() {
        let changed = historical_model_step(Some("initial"), 4, true, ModelRow::SettingsChanged);
        assert(changed == ModelStep::Continue { legacy_known: false }); // checks historical_model_rule with check_historical_model_step in historical_models_and_usage_stop_at_the_next_original_turn
        let legacy = historical_model_step(Some("initial"), 4, false, ModelRow::Turn { sequence: 4, turn_sequence: 4, model: None });
        assert(legacy == ModelStep::Found("unknown"));
        let wrong_sequence = historical_model_step(None, 4, true, ModelRow::Turn { sequence: 5, turn_sequence: 4, model: None });
        assert(wrong_sequence == ModelStep::Continue { legacy_known: true });
    }

    pub fn check_historical_models() {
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
    }
}
