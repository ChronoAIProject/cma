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

    pub open spec fn capture_text_length_rule(expected: u32, text: &[u8], result: bool) -> bool {
        result <==> text@.len() == expected
    }

    pub open spec fn capture_checkpoint_gate_rule<E>(
        validation: Result<(), E>, captured: CapturedAnchor, checkpoint: CheckpointAnchor,
        result: Result<(), CheckpointRejection<E>>,
    ) -> bool {
        match validation {
            Err(error) => result == Err(CheckpointRejection::Invalid(error)),
            Ok(()) => match result {
                Ok(()) => capture_checkpoint_rule(captured, checkpoint, true),
                Err(CheckpointRejection::AnchorMismatch) => capture_checkpoint_rule(captured, checkpoint, false),
                Err(CheckpointRejection::Invalid(_)) => false,
            },
        }
    }

    pub open spec fn capture_head_regression_rule(
        original_revision: u64, original_through: u64, captured_revision: u64, captured_through: u64,
        regressed: bool,
    ) -> bool {
        !regressed <==> original_revision <= captured_revision && original_through <= captured_through
    }

    // The capture gate has one verdict. The text is read only behind an open gate, and then is one text or none.
    #[verifier::prophetic]
    pub open spec fn published_text_answers_once<
        'a, 'b, C, T, E, Gate: FnOnce(&'a C, CapturedAnchor<'b>) -> Result<(), CheckpointRejection<E>>,
        Read: FnOnce(&'a C) -> Option<T>,
    >(
        captured: CapturedAnchor<'b>, checkpoint: &'a C, gate: Gate, published: Read,
    ) -> bool {
        &&& forall |one: Result<(), CheckpointRejection<E>>, other: Result<(), CheckpointRejection<E>>|
            #[trigger] gate.ensures((checkpoint, captured), one) && #[trigger] gate.ensures((checkpoint, captured), other)
                ==> one == other
        &&& forall |open: Result<(), CheckpointRejection<E>>| #[trigger] gate.ensures((checkpoint, captured), open)
            && open is Ok ==> forall |one: Option<T>, other: Option<T>|
                #[trigger] published.ensures((checkpoint,), one) && #[trigger] published.ensures((checkpoint,), other)
                    ==> one == other
    }

    #[verifier::prophetic]
    pub open spec fn capture_published_text_rule<
        'a, 'b, C, T, E, Gate: FnOnce(&'a C, CapturedAnchor<'b>) -> Result<(), CheckpointRejection<E>>,
        Read: FnOnce(&'a C) -> Option<T>,
    >(
        captured: CapturedAnchor<'b>, checkpoint: &'a C, gate: Gate, published: Read,
        result: Result<Option<T>, CheckpointRejection<E>>,
    ) -> bool {
        exists |checked: Result<(), CheckpointRejection<E>>|
            #[trigger] gate.ensures((checkpoint, captured), checked)
            && match checked {
                Err(refusal) => result == Err(refusal),
                Ok(()) => result matches Ok(text) && published.ensures((checkpoint,), text),
            }
    }
}
