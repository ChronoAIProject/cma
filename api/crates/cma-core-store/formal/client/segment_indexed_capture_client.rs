use cma_core_store::segment_indexed_capture::rules::*;
use vstd::prelude::*;

verus! {
    fn binding(bound: &str, captured: &str, turn: u64, through: u64) {
        proof! { reveal_strlit("agent-a"); reveal_strlit("agent-b"); }
        let exact = bound_turn("agent-a", "agent-a", 8, 8);
        assert(exact); // checks capture_binding_rule with segment_indexed_capture_client::binding in segment_indexed_capture::binding_must_match_agent_and_captured_head
        let foreign = bound_turn("agent-a", "agent-b", 8, 8);
        assert(!foreign);
        let result = bound_turn(bound, captured, turn, through);
        assert(result <==> bound@ == captured@ && turn <= through);
    }

    fn tool(call: &str, stored: &str, turn: u64, stored_turn: u64) {
        proof! { reveal_strlit("tool-a"); reveal_strlit("tool-b"); }
        let exact = tool_identity("tool-a", "tool-a", 5, 5);
        assert(exact); // checks capture_tool_rule with segment_indexed_capture_client::tool in segment_indexed_capture::tool_must_match_the_call_and_its_turn
        let foreign = tool_identity("tool-a", "tool-b", 5, 5);
        assert(!foreign);
        let result = tool_identity(call, stored, turn, stored_turn);
        assert(result <==> call@ == stored@ && turn == stored_turn);
    }

    fn checkpoint(capture: CapturedAnchor, checkpoint: CheckpointAnchor) {
        let head = CapturedAnchor {through: 8, active_turn: Some(5), generation: Some(3), conversation: Some("thread")};
        let stored = CheckpointAnchor {through: 8, active_turn: Some(5), generation: 3, conversation: "thread"};
        let exact = checkpoint_anchor(head, stored);
        assert(exact); // checks capture_checkpoint_rule with segment_indexed_capture_client::checkpoint in segment_indexed_capture::checkpoint_is_bound_to_the_complete_capture_anchor
        let unanchored = checkpoint_anchor(CapturedAnchor {conversation: None, ..head}, stored);
        assert(!unanchored);
        let anchored = checkpoint_anchor(capture, checkpoint);
        if anchored {
            assert(capture.through == checkpoint.through && capture.active_turn == checkpoint.active_turn);
            assert(capture.generation == Some(checkpoint.generation));
            assert(capture.conversation.is_some() && capture.conversation.unwrap()@ == checkpoint.conversation@);
        }
    }

    fn interval(original: u64, captured: u64) {
        let exact = capture_interval(u64::MAX - 1, u64::MAX);
        assert(exact == Some(CaptureInterval { first: u64::MAX, last: u64::MAX })); // checks capture_interval_rule with segment_indexed_capture_client::interval in segment_indexed_capture::interval_uses_only_successors_without_wrapping
        let equal = capture_interval(u64::MAX, u64::MAX);
        assert(equal.is_none());
        let regressed = capture_interval(9, 8);
        assert(regressed.is_none());
        let observed = capture_interval(original, captured);
        match observed {
            Some(interval) => {
                assert(interval.first as int == original as int + 1);
                assert(interval.first <= interval.last && interval.last == captured);
            }
            None => { assert(captured <= original); }
        }
    }

    fn text_read(index_bytes: Option<u32>) {
        let closed = capture_text_read(Some(0));
        assert(closed.is_none()); // checks capture_text_read_rule with segment_indexed_capture_client::text_read in segment_indexed_capture::open_text_read_uses_captured_utf8_byte_length
        let missing = capture_text_read(None);
        assert(missing.is_none());
        let open = capture_text_read(Some(2));
        assert(open == Some(2));
        let observed = capture_text_read(index_bytes);
        if let Some(bytes) = observed {
            assert(bytes > 0 && index_bytes == Some(bytes));
        }
    }

    fn text_length(expected: u32, text: &[u8]) {
        let short = capture_text_matches(2, b"a");
        assert(!short); // checks capture_text_length_rule with segment_indexed_capture_client::text_length in segment_indexed_capture::open_text_read_uses_captured_utf8_byte_length
        let exact = capture_text_matches(2, b"ab");
        assert(exact);
        let result = capture_text_matches(expected, text);
        assert(result == (text@.len() == expected));
    }

    fn checkpoint_validation<E>(validation: Result<(), E>, captured: CapturedAnchor, checkpoint: CheckpointAnchor) {
        let head = CapturedAnchor {through: 10, active_turn: Some(5), generation: Some(3), conversation: Some("thread")};
        let stale = CheckpointAnchor {through: 9, active_turn: Some(5), generation: 3, conversation: "thread"};
        let invalid = checkpoint_gate(Err(41u64), head, stale);
        assert(invalid == Err(CheckpointRejection::Invalid(41u64))); // checks capture_checkpoint_gate_rule with segment_indexed_capture_client::checkpoint_validation in segment_indexed_capture::checkpoint_validation_error_precedes_anchor_mismatch
        let mismatch = checkpoint_gate(Ok::<(), u64>(()), head, stale);
        assert(mismatch == Err(CheckpointRejection::AnchorMismatch));
        let ready = checkpoint_gate(Ok::<(), u64>(()), head, CheckpointAnchor { through: 10, ..stale });
        assert(ready.is_ok());
        let ghost original = validation;
        let actual = checkpoint_gate(validation, captured, checkpoint);
        assert(match original {
            Err(error) => actual == Err(CheckpointRejection::Invalid(error)),
            Ok(()) => actual.is_ok() <==> captured.through == checkpoint.through
                && captured.active_turn == checkpoint.active_turn
                && captured.generation == Some(checkpoint.generation)
                && captured.conversation.is_some()
                && captured.conversation.unwrap()@ == checkpoint.conversation@,
        });
    }

    fn regressed(original_revision: u64, original_through: u64, captured_revision: u64, captured_through: u64) {
        let row_regressed = capture_head_regressed(7, 10, 8, 9);
        assert(row_regressed); // checks capture_head_regression_rule with segment_indexed_capture_client::regressed in segment_indexed_capture::either_capture_head_coordinate_can_regress
        let revision_regressed = capture_head_regressed(7, 10, 6, 11);
        assert(revision_regressed);
        let unchanged = capture_head_regressed(7, 10, 7, 10);
        assert(!unchanged);
        let observed = capture_head_regressed(original_revision, original_through, captured_revision, captured_through);
        assert(!observed <==> captured_revision >= original_revision && captured_through >= original_through);
    }

    fn captured_text(head: CapturedAnchor, original: &u64, text: Option<u64>, error: u64) {
        let stale = capture_published_text(
            head, original,
            |_: &u64, _: CapturedAnchor| -> (result: Result<(), CheckpointRejection<u64>>)
                ensures result == Err(CheckpointRejection::AnchorMismatch)
            { Err(CheckpointRejection::AnchorMismatch) },
            |_: &u64| -> (result: Option<u64>) requires false { Some(17) },
        );
        assert(stale == Err(CheckpointRejection::AnchorMismatch)); // checks capture_published_text_rule with segment_indexed_capture_client::captured_text in segment_indexed_capture::only_an_anchored_checkpoint_releases_its_original_text
        let invalid = capture_published_text(
            head, original,
            |_: &u64, _: CapturedAnchor| -> (result: Result<(), CheckpointRejection<u64>>)
                ensures result == Err(CheckpointRejection::Invalid(error))
            { Err(CheckpointRejection::Invalid(error)) },
            |_: &u64| -> (result: Option<u64>) requires false { None },
        );
        assert(invalid == Err(CheckpointRejection::Invalid(error)));
        let retained = capture_published_text(
            head, original,
            |_: &u64, _: CapturedAnchor| -> (result: Result<(), CheckpointRejection<u64>>)
                ensures result == Ok(())
            { Ok(()) },
            |value: &u64| -> (result: Option<u64>) ensures result == Some(*value) { Some(*value) },
        );
        assert(retained == Ok(Some(*original)));
        let observed = capture_published_text(
            head, original,
            |_: &u64, _: CapturedAnchor| -> (result: Result<(), CheckpointRejection<u64>>)
                ensures result == Ok(())
            { Ok(()) },
            |_: &u64| -> (result: Option<u64>) ensures result == text { text },
        );
        assert(observed == Ok(text));
    }

    /// The same capture of the same checkpoint has one text, no text, or one refusal.
    proof fn a_published_text_has_one_answer<
        'a, 'b, C, T, E, Gate: FnOnce(&'a C, CapturedAnchor<'b>) -> Result<(), CheckpointRejection<E>>,
        Read: FnOnce(&'a C) -> Option<T>,
    >(
        captured: CapturedAnchor<'b>, checkpoint: &'a C, gate: Gate, published: Read,
        one: Result<Option<T>, CheckpointRejection<E>>, other: Result<Option<T>, CheckpointRejection<E>>,
    )
        requires
            published_text_answers_once(captured, checkpoint, gate, published),
            capture_published_text_rule(captured, checkpoint, gate, published, one),
            capture_published_text_rule(captured, checkpoint, gate, published, other),
        ensures
            one == other,
    {
    }
}
