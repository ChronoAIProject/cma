verus! {
    pub open spec fn capture_binding_rule(bound: &str, captured: &str, turn: u64, through: u64, result: bool) -> bool {
        !result <==> (bound@ != captured@ || turn > through)
    }

    pub open spec fn capture_tool_rule(call: &str, stored: &str, turn: u64, stored_turn: u64, result: bool) -> bool {
        result <==> (call@, turn) == (stored@, stored_turn)
    }

    pub open spec fn capture_checkpoint_rule(capture: CapturedAnchor, checkpoint: CheckpointAnchor, result: bool) -> bool {
        let captured = (capture.through, capture.active_turn, capture.generation);
        let retained = (checkpoint.through, checkpoint.active_turn, Some(checkpoint.generation));
        result <==> captured == retained && capture.conversation.is_some()
            && capture.conversation.unwrap()@ == checkpoint.conversation@
    }
}
