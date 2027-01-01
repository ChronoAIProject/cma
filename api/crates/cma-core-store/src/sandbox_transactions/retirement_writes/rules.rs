//! Pure decisions of the planned retirement writes.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What an answered write must have matched.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    None,
    MatchedOne,
    MatchedOneCommand,
    MatchedOneOrUpserted,
}

/// Which record a write belongs to. It decides what a duplicate key means.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteErrorClass {
    Default,
    OutboxDebt,
    SandboxEvent,
    SegmentedLog,
    OperationClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementWriteResult {
    Applied,
    Conflict,
    CommandConflict,
    ProofMissing,
}

/// Rule — A checked write applied only when it matched exactly one row. An active proof may be inserted instead. Each check has its own refusal, and an unchecked write always applied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_write_result_rule(check, matched, upserted, result)))]
pub fn retirement_write_result(
    check: WriteCheck,
    matched: u64,
    upserted: bool,
) -> RetirementWriteResult {
    match check {
        WriteCheck::None => RetirementWriteResult::Applied,
        WriteCheck::MatchedOne => {
            if matched == 1 {
                RetirementWriteResult::Applied
            } else {
                RetirementWriteResult::Conflict
            }
        }
        WriteCheck::MatchedOneCommand => {
            if matched == 1 {
                RetirementWriteResult::Applied
            } else {
                RetirementWriteResult::CommandConflict
            }
        }
        WriteCheck::MatchedOneOrUpserted => {
            if matched == 1 || upserted {
                RetirementWriteResult::Applied
            } else {
                RetirementWriteResult::ProofMissing
            }
        }
    }
}

/// Why the server did not answer a batch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulkFailure {
    IncompatibleServer,
    Command(i32),
    Other,
}

/// Rule — The writes go one by one only when the driver refuses the server version or the server answers that it does not know the command, code 59.
#[cfg_attr(verus_keep_ghost, verus_spec(unsupported => ensures bulk_write_unsupported_rule(failure, unsupported)))]
pub fn bulk_write_unsupported(failure: BulkFailure) -> bool {
    match failure {
        BulkFailure::IncompatibleServer => true,
        BulkFailure::Command(code) => code == 59,
        BulkFailure::Other => false,
    }
}

/// What the driver reports about a refused write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedWrite {
    InBatch {
        concern: bool,
        first_code: Option<i32>,
    },
    Single {
        duplicate_key: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteFailureStep {
    Driver,
    OutboxDebt,
    SequenceConflict,
    Conflict,
    OperationClaim,
}

/// Rule — Only a duplicate key gets the meaning of its record. An unknown commit, a failed write concern, another code and a record without its own meaning keep the driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures retirement_write_failure_rule(unknown_commit, refused, class, step)))]
pub fn retirement_write_failure(
    unknown_commit: bool,
    refused: RefusedWrite,
    class: Option<WriteErrorClass>,
) -> WriteFailureStep {
    let duplicate = match refused {
        RefusedWrite::InBatch {
            concern,
            first_code,
        } => !concern && matches!(first_code, Some(11_000)),
        RefusedWrite::Single { duplicate_key } => duplicate_key,
    };
    if unknown_commit || !duplicate {
        return WriteFailureStep::Driver;
    }
    match class {
        Some(WriteErrorClass::OutboxDebt) => WriteFailureStep::OutboxDebt,
        Some(WriteErrorClass::SandboxEvent) => WriteFailureStep::SequenceConflict,
        Some(WriteErrorClass::SegmentedLog) => WriteFailureStep::Conflict,
        Some(WriteErrorClass::OperationClaim) => WriteFailureStep::OperationClaim,
        Some(WriteErrorClass::Default) | None => WriteFailureStep::Driver,
    }
}

/// The code of a refused write and the collection and index that its message names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FailedIndex<'a> {
    pub code: i32,
    pub index: Option<&'a str>,
}

/// Rule — Another writer stored this outbox identity only when every refused write is a duplicate key of one of the two outbox identity indexes. An unknown commit or a failed write concern proves nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(duplicate => ensures outbox_identity_duplicate_rule(unknown_commit, concern, writes, duplicate)))]
pub fn outbox_identity_duplicate(
    unknown_commit: bool,
    concern: bool,
    writes: &[FailedIndex<'_>],
) -> bool {
    if unknown_commit || concern || writes.is_empty() {
        return false;
    }
    let mut seen = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant seen <= writes.len(),
            forall |i: int| 0 <= i < seen ==> names_outbox_identity(writes@[i]),
        decreases writes.len() - seen
    ))]
    while seen < writes.len() {
        let identity = match writes[seen].index {
            Some(index) => {
                index == "outbox_debts index: _id_" || index == "outbox_debts index: debt_key_1"
            }
            None => false,
        };
        if writes[seen].code != 11_000 || !identity {
            return false;
        }
        seen += 1;
    }
    true
}

/// Rule — The first refused write of a batch is the one with the lowest position, together with its own code. The driver lists them in no order.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_refused_rule(writes, first)))]
pub fn first_refused(writes: &[(usize, i32)]) -> Option<(usize, i32)> {
    if writes.is_empty() {
        return None;
    }
    let mut first = writes[0];
    let mut seen = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= seen <= writes.len(),
            writes@.contains(first),
            forall |i: int| 0 <= i < seen ==> first.0 <= (#[trigger] writes@[i]).0,
        decreases writes.len() - seen
    ))]
    while seen < writes.len() {
        if writes[seen].0 < first.0 {
            first = writes[seen];
        }
        seen += 1;
    }
    Some(first)
}

/// Rule — A text is found at its first place from the given position on, byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(place => ensures text_place_rule(message, from, text, place)))]
pub fn text_place(message: &[u8], from: usize, text: &[u8]) -> Option<usize> {
    let mut at = from;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant from <= at,
            forall |i: int| from <= i < at ==> !#[trigger] text_at(message@, i, text@),
        decreases message.len() - at
    ))]
    while at <= message.len() && text.len() <= message.len() - at {
        let mut same = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant same <= text.len(),
                at <= message.len(),
                text.len() <= message.len() - at,
                forall |i: int| 0 <= i < same ==> (#[trigger] text@[i]) == message@[at + i],
            decreases text.len() - same
        ))]
        while same < text.len() && message[at + same] == text[same] {
            same += 1;
        }
        if same == text.len() {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Rule — The index name of a duplicate key message ends at the first " dup key:" after the first " collection: " and starts behind the last dot between the two. A message without one of the three names no index, and text behind " dup key:" is never read.
#[cfg_attr(verus_keep_ghost, verus_spec(range => ensures index_name_range_rule(message, range)))]
pub fn index_name_range(message: &[u8]) -> Option<(usize, usize)> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(message@.len() == message.len()); }
    let from = match text_place(message, 0, b" collection: ") {
        Some(at) => at + 13,
        None => return None,
    };
    let end = match text_place(message, from, b" dup key:") {
        Some(at) => at,
        None => return None,
    };
    let mut start = end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant from <= start <= end <= message.len(),
            13 <= from,
            first_text(message@, 0, b" collection: "@, from - 13),
            first_text(message@, from as int, b" dup key:"@, end as int),
            forall |i: int| start <= i < end ==> (#[trigger] message@[i]) != 46u8,
        decreases start
    ))]
    while start > from {
        if message[start - 1] == b'.' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(index_name(message@, from - 13, start as int, end as int)); }
            return Some((start, end));
        }
        start -= 1;
    }
    None
}
