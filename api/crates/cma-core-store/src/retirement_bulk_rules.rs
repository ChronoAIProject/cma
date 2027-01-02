//! Check the outcomes of Retire's ordered child and evidence writes.

use crate::agent_log_reader_rules::active_proof_write_confirmed;
use crate::worktrees::rules::cas_matched_one;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_bulk_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    None,
    MatchedOne,
    MatchedOneCommand,
    MatchedOneOrUpserted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetirementWriteRefusal {
    Conflict,
    CommandConflict,
    ActiveProofMissing,
}

/// Rule — Each retirement write retains its own acknowledgement and exact refusal.
/// A command requires one match even when an upsert is recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_update_result(check, matched, upserted, result)
))]
pub fn check_retirement_update(
    check: WriteCheck,
    matched: u64,
    upserted: bool,
) -> Result<(), RetirementWriteRefusal> {
    use RetirementWriteRefusal as Refusal;

    match check {
        WriteCheck::None => Ok(()),
        WriteCheck::MatchedOne if !cas_matched_one(matched) => Err(Refusal::Conflict),
        WriteCheck::MatchedOneCommand if !cas_matched_one(matched) => Err(Refusal::CommandConflict),
        WriteCheck::MatchedOneOrUpserted if !active_proof_write_confirmed(matched, upserted) => {
            Err(Refusal::ActiveProofMissing)
        }
        _ => Ok(()),
    }
}

/// The actual result associated with one planned write index.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementWriteOutcome {
    pub check: WriteCheck,
    pub acknowledgement: Option<(u64, bool)>,
}

/// Rule — Check every planned index in order and return the exact first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_bulk_result(writes@, result)
))]
pub fn check_retirement_bulk(
    writes: &[RetirementWriteOutcome],
) -> Result<(), RetirementWriteRefusal> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= writes@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] retirement_write_accepted(writes@[i]),
        decreases writes@.len() - index,
    ))]
    while index < writes.len() {
        let write = writes[index];
        let (matched, upserted) = write.acknowledgement.unwrap_or((0, false));
        if let Err(error) = check_retirement_update(write.check, matched, upserted) {
            #[cfg(verus_keep_ghost)]
            vstd::prelude::proof! {
                assert(retirement_write_result(writes@[index as int], Err(error)));
                assert(retirement_bulk_result(writes@, Err(error)));
            }
            return Err(error);
        }
        #[cfg(verus_keep_ghost)]
        vstd::prelude::proof! {
            assert(retirement_write_accepted(writes@[index as int]));
        }
        index += 1;
    }
    Ok(())
}

/// Rule — Keep the original driver error for unknown commit and write concern errors.
/// Otherwise only the earliest reported write can select an in-bounds duplicate.
#[cfg_attr(verus_keep_ghost, verus_spec(duplicate =>
    ensures retirement_bulk_duplicate_result(unknown, concern_errors, errors@, planned, duplicate)
))]
pub fn retirement_bulk_duplicate(
    unknown: bool,
    concern_errors: bool,
    errors: &[(usize, i32)],
    planned: usize,
) -> Option<usize> {
    if unknown || concern_errors || errors.is_empty() {
        return None;
    }
    let mut first = 0;
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            !unknown && !concern_errors,
            first < index <= errors@.len(),
            forall|i: int| 0 <= i < index ==> bulk_error_precedes(errors@, first as int, i),
        decreases errors@.len() - index,
    ))]
    while index < errors.len() {
        let previous = first;
        if errors[index].0 < errors[previous].0 {
            first = index;
        }
        #[cfg(verus_keep_ghost)]
        vstd::prelude::proof! {
            assert forall|i: int| 0 <= i < index + 1
                implies #[trigger] bulk_error_precedes(errors@, first as int, i) by {
                if i < index {
                    assert(bulk_error_precedes(errors@, previous as int, i));
                }
            }
        }
        index += 1;
    }
    let (at, code) = errors[first];
    if code == 11_000 && at < planned {
        Some(at)
    } else {
        None
    }
}
