//! Exact receipt and command readback after claiming a retained Turn.

use super::turn_rules::{turn_readback, ReadbackPair};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptReadback<'a, R> {
    pub record: &'a R,
    pub admitted: &'a str,
    pub order: u64,
    pub cursor: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CommandReadback<'a, C> {
    pub record: &'a C,
    pub key: &'a str,
    pub revision: u64,
    pub target: Option<u64>,
}

// Rule — Match the original receipt's time, order, cursor and complete typed contents.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires receipt_readback_answers(&original, &observed, equal),
    ensures receipt_readback_rule(&original, &observed, equal, same)
))]
pub fn same_turn_receipt<'a, R>(
    original: ReceiptReadback<'a, R>,
    observed: ReceiptReadback<'a, R>,
    equal: impl Fn(&'a R, &'a R) -> bool,
) -> bool {
    let pair = ReadbackPair::Receipt {
        original: original.record,
        observed: observed.record,
        admitted: original.admitted,
        actual_admission: observed.admitted,
        order: original.order,
        actual_order: observed.order,
        cursor: original.cursor,
        actual_cursor: observed.cursor,
    };
    turn_readback(pair, equal)
}

// Rule — Match the original key, revision and target and the complete command including its current lease, work and edit.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires command_readback_answers(&original, &observed, equal),
    ensures command_readback_rule(&original, &observed, equal, same)
))]
pub fn same_turn_command<'a, C>(
    original: CommandReadback<'a, C>,
    observed: CommandReadback<'a, C>,
    equal: impl Fn(&'a C, &'a C) -> bool,
) -> bool {
    let pair = ReadbackPair::Command {
        original: original.record,
        observed: observed.record,
        key: original.key,
        actual_key: observed.key,
        revision: original.revision,
        actual_revision: observed.revision,
        target: original.target,
        actual_target: observed.target,
    };
    turn_readback(pair, equal)
}
