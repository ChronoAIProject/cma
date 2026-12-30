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
}
