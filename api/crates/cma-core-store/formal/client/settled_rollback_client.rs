use cma_core_store::work_schema::settled_rollback::rules::{
    receipt_bounds, receipt_integer, receipt_operation, receipt_runtime_matches, rollback_for_display, target_binding_matches,
    terminal_receipt_fence, unfinished_failed_request, ReceiptBounds, RollbackReceiptRuntime,
    RollbackTarget, TerminalReceipt, TerminalReceiptError,
};
use vstd::prelude::*;

verus! {
    pub fn check_runtime_binding(receipt: RollbackReceiptRuntime<'_>, image: &str, id: &str) {
        let result = receipt_runtime_matches(receipt, "wanted", image, id);
        assert(result ==> receipt.runtime_id.is_some() && receipt.runtime_id.unwrap()@ == id@);
        let retained = RollbackReceiptRuntime {
            target_image: Some("wanted"), original_image: Some("old"),
            actual_image: Some("old"), runtime_id: Some("runtime-1"),
        };
        let good = receipt_runtime_matches(retained, "wanted", "old", "runtime-1");
        let changed = RollbackReceiptRuntime { actual_image: Some("wanted"), ..retained };
        let wrong = receipt_runtime_matches(changed, "wanted", "old", "runtime-1");
        assert(good && !wrong); // checks settled_rollback_runtime_binding with settled_rollback_client::check_runtime_binding in settled_rollback::retained_receipt_binds_both_images_and_runtime
    }

    pub fn check_target_binding(target: RollbackTarget<'_>, operation: &str, origin: u64) {
        let result = target_binding_matches(target, operation, origin, "wanted");
        assert(result ==> target.origin_fence == Some(origin));
        let retained = RollbackTarget {
            operation_id: Some("update-1"), origin_fence: Some(7), target_image: Some("wanted"),
        };
        let good = target_binding_matches(retained, "update-1", 7, "wanted");
        let wrong_origin = target_binding_matches(retained, "update-1", 8, "wanted");
        let wrong_op = target_binding_matches(retained, "update-2", 7, "wanted");
        assert(good && !wrong_origin && !wrong_op); // checks settled_rollback_target_binding with settled_rollback_client::check_target_binding in settled_rollback::retained_target_binds_operation_origin_and_image
    }

    pub fn check_unfinished_request(
        started: bool, completed: bool, failed: bool, failure: bool, transitioned: bool,
    ) {
        let eligible = unfinished_failed_request(started, completed, failed, failure, transitioned);
        assert(eligible ==> started && failure && !(completed || failed || transitioned));
        let unfinished = unfinished_failed_request(true, false, false, true, false);
        let settled = unfinished_failed_request(true, false, true, true, false);
        assert(unfinished && !settled); // checks settled_rollback_unfinished_request with settled_rollback_client::check_unfinished_request in settled_rollback::rollback_recognizes_only_an_unfinished_failed_request
    }

    pub fn check_receipt_bounds(write_fence: u64, origin_fence: u64) {
        let candidate = receipt_bounds(Some(200), Some(100), Some(write_fence), Some(origin_fence), Some(3));
        assert(candidate.is_some() ==> 0 < origin_fence <= write_fence);
        let allowed = receipt_bounds(Some(200), Some(100), Some(7), Some(7), Some(3));
        let too_new = receipt_bounds(Some(200), Some(100), Some(7), Some(8), Some(3));
        let zero_generation = receipt_bounds(Some(200), Some(100), Some(7), Some(7), Some(0));
        let expected = Some(ReceiptBounds {
            target_deadline_at_ms: 100, write_fence: 7, origin_fence: 7, generation: 3,
        });
        assert(allowed == expected && too_new.is_none() && zero_generation.is_none()); // checks settled_rollback_receipt_bounds with settled_rollback_client::check_receipt_bounds in settled_rollback::rollback_receipt_keeps_the_exact_fences_and_target_deadline
    }

    pub fn check_receipt_marker() {
        let lower = [b'a'; 64];
        let upper = [b'A'; 64];
        proof {
            assert forall |index: int| 0 <= index < 64 implies #[trigger] lower@[index] == 97 by {};
            assert(upper@[0] == 65);
        }
        let good = receipt_operation(Some(true), Some("request"), Some("update-1"), Some(&lower));
        let unset = receipt_operation(None, Some("request"), Some("update-1"), Some(&lower));
        let empty = receipt_operation(Some(true), Some("request"), Some(""), Some(&lower));
        let malformed = receipt_operation(Some(true), Some("request"), Some("update-1"), Some(&upper));
        assert(unset.is_none() && empty.is_none() && malformed.is_none());
        assert(good == Some("update-1")); // checks settled_rollback_receipt_marker with settled_rollback_client::check_receipt_marker in settled_rollback::rollback_receipt_requires_its_flag_and_stored_identity
    }

    pub fn check_terminal_receipt() {
        let lower = [b'a'; 64];
        proof {
            assert forall |index: int| 0 <= index < 64 implies #[trigger] lower@[index] == 97 by {};
        }
        let absent = terminal_receipt_fence(TerminalReceipt::Absent);
        let malformed = terminal_receipt_fence(TerminalReceipt::Malformed);
        let zero = terminal_receipt_fence(TerminalReceipt::Fields { fence: Some(0), digest: Some(&lower) });
        assert(absent == Ok(None) && malformed == Err(TerminalReceiptError::Document) && zero == Ok(Some(0)));
        let bad_fence = terminal_receipt_fence(TerminalReceipt::Fields { fence: Some(-1), digest: None });
        let bad_digest = terminal_receipt_fence(TerminalReceipt::Fields { fence: Some(1), digest: None });
        assert(bad_digest == Err(TerminalReceiptError::Digest));
        assert(bad_fence == Err(TerminalReceiptError::Fence)); // checks settled_rollback_terminal_receipt with settled_rollback_client::check_terminal_receipt in settled_rollback::terminal_receipt_keeps_bson_widths_and_refusal_order
    }

    pub fn check_integer_width(legacy: i32) {
        let widened = receipt_integer(None, Some(legacy));
        assert(widened.is_some());
        let negative = receipt_integer(None, Some(-7));
        let wide = receipt_integer(Some(4_294_967_296), None);
        let conflicting = receipt_integer(Some(9), Some(8));
        let absent = receipt_integer(None, None);
        assert(wide == Some(4_294_967_296i64) && conflicting == Some(9i64) && absent.is_none());
        assert(negative == Some(-7i64)); // checks settled_rollback_integer_width with settled_rollback_client::check_integer_width in settled_rollback::terminal_receipt_keeps_bson_widths_and_refusal_order
    }

    pub fn check_rollback_display<E>(read: Result<bool, E>) {
        let ghost input = read;
        let display = rollback_for_display(read);
        let ghost observed = display;
        assert(input is Ok ==> observed == (input->Ok_0, None));
        assert(input is Err ==> !observed.0 && observed.1 == Some(input->Err_0));
        let settled = rollback_for_display::<u64>(Ok(true));
        let absent = rollback_for_display::<u64>(Ok(false));
        let malformed = rollback_for_display(Err(17u64));
        assert(settled == (true, None) && absent == (false, None));
        assert(!malformed.0 && malformed.1 == Some(17)); // checks settled_rollback_display with settled_rollback_client::check_rollback_display in settled_rollback::display_reports_the_original_error_and_keeps_readable_answers
    }
}
