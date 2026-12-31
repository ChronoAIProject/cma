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
