use crate::compared::rules::{agree, one_answer};
use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn recovery_caller_rule(caller: RecoveryCaller<'_>, visible: bool) -> bool {
    visible <==> caller.controls_any || (caller.uses_own && caller.subject@ == caller.owner@)
}

pub open spec fn recovery_count_rule(live: u64, counted: u8) -> bool {
    counted == if live <= 255 { live as int } else { 255 }
}

pub open spec fn recovery_attempt_rule(failure: AttemptFailure, end: AttemptEnd) -> bool {
    match failure {
        AttemptFailure::Refused => end is Refusal,
        AttemptFailure::Driver { transient, duplicate } => {
            &&& (end is Again <==> transient)
            &&& (end is Conflict <==> !transient && duplicate)
            &&& (end is Unavailable <==> !transient && !duplicate)
        },
    }
}

pub open spec fn recovery_uncertain_rule<M, T>(written: Option<M>, at: Option<T>, next: UncertainCommit<M, T>) -> bool {
    &&& (next is Report <==> written is None)
    &&& (next is Untimed <==> written is Some && at is None)
    &&& (written is Some && at is Some ==> next == UncertainCommit::Prove { written: written->0, at: at->0 })
}

pub open spec fn recovery_path_rule(term: LockTerm, path: &str) -> bool {
    path@ == match term {
        LockTerm::Id => "_id"@,
        LockTerm::Version => "document_schema_version"@,
        LockTerm::Revision => "revision"@,
        LockTerm::Absent(field) => field@,
        LockTerm::ChildAgent => "record.agent_id"@,
        LockTerm::NextNumber => "next_worktree_number"@,
        LockTerm::LastSequence => "last_seq"@,
        LockTerm::RecordedSequence => "record.conversation.last_seq"@,
    }
}

/// A stored row as an equality query sees it. `fields` has every path that exists.
pub struct StoredRow {
    pub cell: spec_fn(LockTerm) -> StoredCell,
    pub fields: Set<Seq<char>>,
}

pub open spec fn lock_term_holds(term: LockTerm, row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    match term {
        LockTerm::Absent(field) => !row.fields.contains(field@),
        _ => cell_matches((row.cell)(term), read(term)),
    }
}

pub open spec fn five_hold(terms: Seq<LockTerm>, row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    &&& lock_term_holds(terms[0], row, read)
    &&& lock_term_holds(terms[1], row, read)
    &&& lock_term_holds(terms[2], row, read)
    &&& lock_term_holds(terms[3], row, read)
    &&& lock_term_holds(terms[4], row, read)
}

/// What the query with these five terms answers for a stored row.
pub open spec fn five_selected(terms: [LockTerm; 5], row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    five_hold(terms@, row, read)
}

/// What the query with these six terms answers for a stored row.
pub open spec fn six_selected(terms: [LockTerm; 6], row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    five_hold(terms@, row, read) && lock_term_holds(terms@[5], row, read)
}

pub open spec fn cell_is_read(term: LockTerm, row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    cell_matches((row.cell)(term), read(term))
}

/// The row that was read, at its revision and in the ordinary envelope, while no reuse cleanup runs.
pub open spec fn versioned_row(row: StoredRow, read: spec_fn(LockTerm) -> int) -> bool {
    &&& cell_is_read(LockTerm::Id, row, read)
    &&& cell_is_read(LockTerm::Version, row, read)
    &&& cell_is_read(LockTerm::Revision, row, read)
    &&& !row.fields.contains("channel_reuse_cleanup_execution"@)
}

pub open spec fn worktree_recovery_parent_rule(terms: [LockTerm; 5]) -> bool {
    forall |row: StoredRow, read: spec_fn(LockTerm) -> int|
        #[trigger] five_selected(terms, row, read) <==> {
            &&& versioned_row(row, read)
            &&& !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
        }
}

pub open spec fn recovery_worktree_rule(terms: [LockTerm; 5]) -> bool {
    forall |row: StoredRow, read: spec_fn(LockTerm) -> int|
        #[trigger] five_selected(terms, row, read) <==> {
            &&& versioned_row(row, read)
            &&& cell_is_read(LockTerm::ChildAgent, row, read)
        }
}

pub open spec fn recovery_workspace_rule(terms: [LockTerm; 6]) -> bool {
    forall |row: StoredRow, read: spec_fn(LockTerm) -> int|
        #[trigger] six_selected(terms, row, read) <==> {
            &&& versioned_row(row, read)
            &&& !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
            &&& cell_is_read(LockTerm::NextNumber, row, read)
        }
}

/// The envelope version is not among these terms: the log writer checks it itself.
pub open spec fn recovery_agent_rule(terms: [LockTerm; 6]) -> bool {
    forall |row: StoredRow, read: spec_fn(LockTerm) -> int|
        #[trigger] six_selected(terms, row, read) <==> {
            &&& cell_is_read(LockTerm::Id, row, read)
            &&& cell_is_read(LockTerm::Revision, row, read)
            &&& cell_is_read(LockTerm::LastSequence, row, read)
            &&& cell_is_read(LockTerm::RecordedSequence, row, read)
            &&& !row.fields.contains("channel_reuse_cleanup_execution"@)
            &&& !row.fields.contains("channel_history_seal"@)
        }
}

pub open spec fn recovery_fence_rule(fence: u64, expected: Option<u64>) -> bool {
    expected == if fence == 0 { None } else { Some(fence) }
}

pub open spec fn recovery_write_rule<F>(format: Option<F>, write: AgentWrite) -> bool {
    write is Publication <==> format is Some
}

pub open spec fn recovery_parents_rule(found: RecoveryParents<'_>, expected: RecoveryParents<'_>, proved: bool) -> bool {
    proved <==> {
        &&& found.workspace@ == expected.workspace@
        &&& found.workspace_owner@ == expected.workspace_owner@
        &&& found.workspace_sandbox@ == expected.workspace_sandbox@
        &&& expected.workspace_revision <= found.workspace_revision
        &&& expected.next_number <= found.next_number
        &&& found.sandbox@ == expected.sandbox@
        &&& found.sandbox_owner@ == expected.sandbox_owner@
    }
}

#[verifier::prophetic]
pub open spec fn recovery_agent_evidence_rule<'a, A, E, L, M, R, N>(found: RecoveredAgent<'a, A, E, L, M, R, N>, proved: bool) -> bool
    where E: Fn(&'a A, &'a A) -> bool, M: Fn(&'a L, &'a L) -> bool, N: Fn(&'a R, &'a R) -> bool
{
    proved <==> {
        &&& agree(found.agent)
        &&& agree(found.recoveries)
        &&& found.written_revision <= found.revision
        &&& (found.revision == found.written_revision ==> agree(found.lease))
    }
}

/// The retained Worktree is read only after the Agent has proved the recovery, and the successor only
/// after the retained one. Each read then has one answer.
#[verifier::prophetic]
pub open spec fn recovery_reads_answer<E, F: FnOnce() -> Result<bool, E>, G: FnOnce() -> Result<bool, E>>(
    agent: bool, retained: F, successor: G,
) -> bool {
    agent ==> {
        &&& crate::rules::answers_one_result(retained)
        &&& (retained.ensures((), Ok::<bool, E>(true)) ==> crate::rules::answers_one_result(successor))
    }
}

#[verifier::prophetic]
pub open spec fn recovery_proof_rule<E, F: FnOnce() -> Result<bool, E>, G: FnOnce() -> Result<bool, E>>(
    agent: bool, retained: F, successor: G, proved: Result<bool, E>,
) -> bool {
    if agent {
        exists |first: Result<bool, E>| #[trigger] retained.ensures((), first)
            && if first == Ok::<bool, E>(true) { successor.ensures((), proved) } else { proved == first }
    } else {
        proved == Ok::<bool, E>(false)
    }
}

}
