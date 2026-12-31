//! Order of the runtime output receipts that one conversation has recorded.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_position_spec.rs");

/// The latest recorded receipt, compared with the one that arrives now.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedReceipt {
    pub same_stream: bool,
    pub cursor: u64,
    pub same_payload: bool,
}

/// What an arriving receipt is to the recorded ones.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptStep {
    Next,
    Replayed,
    Discontinuous,
}

// Rule — A receipt has a positive cursor, a conversation name of at most 4096 bytes and a payload digest of 64 hexadecimal digits.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures receipt_shape_rule(conversation, cursor, digest, valid),
))]
pub fn valid_receipt_shape(conversation: &str, cursor: u64, digest: &str) -> bool {
    let bytes = digest.as_bytes();
    if conversation.as_bytes().len() > 4096 || cursor == 0 || bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == digest.spec_bytes(),
            index <= bytes.len(),
            forall |i: int| 0 <= i < index ==> hexadecimal_digit(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, 48..=57 | 65..=70 | 97..=102) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A stream starts at cursor 1 and grows by one. An earlier cursor is a replay, and so is the latest one with the same payload. Every other receipt breaks the order.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures receipt_step_rule(previous, cursor, step),
))]
pub fn receipt_step(previous: Option<RecordedReceipt>, cursor: u64) -> ReceiptStep {
    match previous {
        Some(recorded) => {
            if !recorded.same_stream || (cursor == recorded.cursor && !recorded.same_payload) {
                ReceiptStep::Discontinuous
            } else if cursor <= recorded.cursor {
                ReceiptStep::Replayed
            } else if cursor - recorded.cursor == 1 {
                ReceiptStep::Next
            } else {
                ReceiptStep::Discontinuous
            }
        }
        None => {
            if cursor == 1 {
                ReceiptStep::Next
            } else {
                ReceiptStep::Discontinuous
            }
        }
    }
}

// Rule — A checkpoint supports a reopened conversation when it is current, or when it belongs to an earlier runtime generation and is not ahead of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(supported =>
    ensures reopened_checkpoint_rule(recorded, generation, after_seq, last_seq, current, supported),
))]
pub fn supports_reopened_output(
    recorded: u64,
    generation: Option<u64>,
    after_seq: u64,
    last_seq: u64,
    current: bool,
) -> bool {
    match generation {
        Some(generation) => current || (recorded < generation && after_seq <= last_seq),
        None => false,
    }
}

// Rule — A checkpoint keeps its recorded receipt when no new one arrives, or when a terminal arrives late with an earlier cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    ensures kept_receipt_rule(arriving, recorded, late_terminal, kept),
))]
pub fn keeps_recorded_receipt(
    arriving: Option<u64>,
    recorded: Option<u64>,
    late_terminal: bool,
) -> bool {
    match (arriving, recorded) {
        (Some(arriving), Some(recorded)) => late_terminal && arriving < recorded,
        (None, Some(_)) => true,
        _ => false,
    }
}
