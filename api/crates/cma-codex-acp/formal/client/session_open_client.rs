use cma_codex_acp::{needs_history_read, plan_native_open, NativeOpenPlan, OpenKind, PendingOpen};
use vstd::prelude::*;

verus! {

pub fn check_native_open_binding() {
    let first = plan_native_open(PendingOpen {
        kind: OpenKind::Load, thread_id: Some("retained"), native_calls: 0, invalid: false,
        binding: Some(1u32), carried: Some(2u32),
    }, OpenKind::Resume, Some("retained"), true);
    assert(first == NativeOpenPlan::Count(Some((OpenKind::Load, 1u32, Some(2u32))))); // checks native_open_plan as native-open with session_open::check_native_open_binding in native_open_completion_plan_preserves_the_bound_session
    let wrong_thread = plan_native_open(PendingOpen {
        kind: OpenKind::Load, thread_id: Some("retained"), native_calls: 0, invalid: false,
        binding: Some(1u32), carried: Some(2u32),
    }, OpenKind::Resume, Some("different"), true);
    assert(wrong_thread == NativeOpenPlan::Invalidate);
    let duplicate = plan_native_open(PendingOpen {
        kind: OpenKind::Load, thread_id: Some("retained"), native_calls: 1, invalid: false,
        binding: Some(1u32), carried: Some(2u32),
    }, OpenKind::Resume, Some("retained"), true);
    assert(duplicate == NativeOpenPlan::Count(None));
}

pub fn check_history_read() {
    let load = needs_history_read(OpenKind::Load, false);
    let inline = needs_history_read(OpenKind::Load, true);
    let resume = needs_history_read(OpenKind::Resume, false);
    let new = needs_history_read(OpenKind::New, false);
    assert(load && !inline && !resume && !new); // checks history_read_rule as history-read with session_open::check_history_read in history_read_is_only_for_load_without_inline_turns
}

}
