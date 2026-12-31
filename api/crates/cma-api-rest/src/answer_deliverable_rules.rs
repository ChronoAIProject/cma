//! REST identity checks for answers and task delivery confirmation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("answer_deliverable_rules_spec.rs");

/// A deliverable refers to a positive answer event in its canonical wire form.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures answer_event_sequence_rule(answer@, result)))]
pub fn answer_event_sequence(answer: &[u8]) -> Option<u64> {
    if answer.len() < 7 {
        return None;
    }
    let prefix: &[u8] = &[b'e', b'v', b'e', b'n', b't', b':'];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        vstd::assert_seqs_equal!(prefix@ == seq![b'e', b'v', b'e', b'n', b't', b':']);
    }
    if !crate::entity_tag_equal(&answer[..6], prefix) {
        return None;
    }
    let digits = &answer[6..];
    if digits[0] <= b'0' || digits[0] > b'9' {
        return None;
    }
    let sequence = crate::parse_entry_timestamp(digits)?;
    if sequence == 0 {
        return None;
    }
    Some(sequence)
}

/// Confirm the original nonempty task ID only within the wire byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delivery_task_id_rule(task@, result)))]
pub fn delivery_task_id_allowed(task: &[u8]) -> bool {
    !task.is_empty() && task.len() <= 80
}
