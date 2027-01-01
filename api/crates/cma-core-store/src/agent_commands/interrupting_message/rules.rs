//! Whether an interruption and its message are new, and where its message comes from.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredPair {
    New,
    Repeat,
    Conflict,
}

// Rule — A pair is repeated only when both halves are stored, and it is new only when the key has no row at all. One half alone belongs to another request.
#[cfg_attr(verus_keep_ghost, verus_spec(pair => ensures stored_pair_rule(control, message, unused_key, pair)))]
pub fn stored_pair(control: bool, message: bool, unused_key: bool) -> StoredPair {
    match (control, message) {
        (true, true) => StoredPair::Repeat,
        (false, false) => {
            if unused_key {
                StoredPair::New
            } else {
                StoredPair::Conflict
            }
        }
        _ => StoredPair::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairMessage {
    Reserved,
    Repeat,
    Conflict,
}

// Rule — A new pair has its message from the reservation of its control, and a repeated pair reads the stored one. Any other answer is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures pair_message_rule(existing, reserved, message)))]
pub fn pair_message(existing: bool, reserved: bool) -> PairMessage {
    match (existing, reserved) {
        (false, true) => PairMessage::Reserved,
        (true, false) => PairMessage::Repeat,
        _ => PairMessage::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PairAnswer {
    Return,
    /// Compare the deadline of the Stop with the current time.
    AskClock,
    Conflict,
}

// Rule — A repeated pair is returned without asking the clock, however long ago it expired. A new one is returned only when its Stop is still live after the last write.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures pair_answer_rule(message, live, answer)))]
pub fn pair_answer(message: PairMessage, live: Option<bool>) -> PairAnswer {
    match (message, live) {
        (PairMessage::Repeat, _) | (PairMessage::Reserved, Some(true)) => PairAnswer::Return,
        (PairMessage::Reserved, None) => PairAnswer::AskClock,
        (PairMessage::Reserved, Some(false)) | (PairMessage::Conflict, _) => PairAnswer::Conflict,
    }
}
