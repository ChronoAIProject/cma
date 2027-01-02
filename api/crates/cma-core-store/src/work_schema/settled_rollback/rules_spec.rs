verus! {
    pub open spec fn retained_text(stored: Option<&str>, expected: &str) -> bool {
        stored.is_some() && stored.unwrap()@ == expected@
    }

    pub open spec fn settled_rollback_runtime_binding(
        receipt: RollbackReceiptRuntime<'_>, requested_image: &str,
        retained_image: &str, retained_id: &str, matches: bool,
    ) -> bool {
        matches <==> {
            &&& retained_text(receipt.target_image, requested_image)
            &&& retained_text(receipt.original_image, retained_image)
            &&& retained_text(receipt.actual_image, retained_image)
            &&& retained_text(receipt.runtime_id, retained_id)
        }
    }

    pub open spec fn settled_rollback_target_binding(
        target: RollbackTarget<'_>, operation_id: &str, origin_fence: u64,
        requested_image: &str, matches: bool,
    ) -> bool {
        matches <==> {
            &&& retained_text(target.operation_id, operation_id)
            &&& target.origin_fence == Some(origin_fence)
            &&& retained_text(target.target_image, requested_image)
        }
    }

    pub open spec fn settled_rollback_unfinished_request(
        started: bool, completed: bool, failed_at: bool,
        failure: bool, retained_transition: bool, eligible: bool,
    ) -> bool {
        eligible <==> started && !completed && !failed_at && failure && !retained_transition
    }

    pub open spec fn settled_rollback_receipt_bounds(
        rollback_deadline: Option<i64>, target_deadline: Option<i64>, write_fence: Option<u64>,
        origin_fence: Option<u64>, generation: Option<u64>, result: Option<ReceiptBounds>,
    ) -> bool {
        &&& (result.is_some() <==> {
            &&& rollback_deadline.is_some()
            &&& target_deadline.is_some()
            &&& write_fence.is_some()
            &&& origin_fence.is_some()
            &&& generation.is_some()
            &&& 1 <= origin_fence.unwrap() <= write_fence.unwrap()
            &&& 1 <= generation.unwrap()
        })
        &&& (result.is_some() ==> {
            let bounds = result.unwrap();
            &&& target_deadline == Some(bounds.target_deadline_at_ms)
            &&& write_fence == Some(bounds.write_fence)
            &&& origin_fence == Some(bounds.origin_fence)
            &&& generation == Some(bounds.generation)
        })
    }

    pub open spec fn settled_rollback_receipt_marker(
        rollback: Option<bool>, request_id: Option<&str>, operation_id: Option<&str>,
        digest: Option<&[u8]>, selected: Option<&str>,
    ) -> bool {
        &&& (selected.is_some() <==> {
            &&& rollback == Some(true)
            &&& request_id.is_some() && request_id.unwrap()@ != ""@
            &&& operation_id.is_some() && operation_id.unwrap()@ != ""@
            &&& digest.is_some() && crate::rules::lower_hex_rule(digest.unwrap()@, true)
        })
        &&& (selected.is_some() ==> selected == operation_id)
    }

    pub open spec fn settled_rollback_terminal_receipt(
        receipt: TerminalReceipt<'_>, result: Result<Option<i64>, TerminalReceiptError>,
    ) -> bool {
        match receipt {
            TerminalReceipt::Absent => result == Ok(None),
            TerminalReceipt::Malformed => result == Err(TerminalReceiptError::Document),
            TerminalReceipt::Fields { fence, digest } => {
                let valid_fence = fence.is_some() && fence.unwrap() >= 0;
                let valid_digest = digest.is_some()
                    && crate::rules::lower_hex_rule(digest.unwrap()@, true);
                &&& (!valid_fence ==> result == Err(TerminalReceiptError::Fence))
                &&& (valid_fence && !valid_digest ==> result == Err(TerminalReceiptError::Digest))
                &&& (valid_fence && valid_digest ==> result == Ok(fence))
            },
        }
    }

    pub open spec fn settled_rollback_integer_width(
        wide: Option<i64>, narrow: Option<i32>, integer: Option<i64>,
    ) -> bool {
        &&& (integer.is_some() <==> wide.is_some() || narrow.is_some())
        &&& (wide.is_some() ==> integer == wide)
        &&& (wide.is_none() && narrow.is_some() ==> integer.unwrap() as int == narrow.unwrap() as int)
    }

    pub open spec fn settled_rollback_display<E>(
        read: Result<bool, E>, display: (bool, Option<E>),
    ) -> bool {
        match read {
            Ok(settled) => display == (settled, None),
            Err(error) => !display.0 && display.1 == Some(error),
        }
    }
}
