verus! {
    use vstd::string::StringSliceAdditionalSpecFns;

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

    pub open spec fn capture_interval_rule(original: u64, captured: u64, result: Option<CaptureInterval>) -> bool {
        match result {
            Some(interval) => interval.first as int == original as int + 1
                && interval.first <= interval.last && interval.last == captured,
            None => captured <= original,
        }
    }

    pub open spec fn capture_text_read_rule(index_bytes: Option<u32>, result: Option<u32>) -> bool {
        match result {
            Some(bytes) => 0 < bytes && index_bytes == Some(bytes),
            None => index_bytes.is_none() || index_bytes == Some(0),
        }
    }

    pub open spec fn capture_text_length_rule(expected: u32, text: &str, result: bool) -> bool {
        result <==> text.spec_bytes().len() == expected
    }
}
