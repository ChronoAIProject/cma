verus! {

pub open spec fn cleanup_fences_rule(publication_scoped: bool, fences: bool) -> bool {
    fences != publication_scoped
}

#[verifier::prophetic]
pub open spec fn cleanup_parent_released_rule<P, F: FnOnce(P, P) -> bool>(
    current: P, expected: P, same: F, reuse_cleanup: bool, released: bool,
) -> bool {
    if released {
        !reuse_cleanup && same.ensures((current, expected), true)
    } else {
        reuse_cleanup || same.ensures((current, expected), false)
    }
}

pub open spec fn removal_read_rule(done: usize, read: Option<RemovalRead>) -> bool {
    &&& (read is None) == (done >= 4)
    &&& (read == Some(RemovalRead::ReuseTombstones)) == (done == 0)
    &&& (read == Some(RemovalRead::WorkspaceTombstones)) == (done == 1)
    &&& (read == Some(RemovalRead::Agents)) == (done == 2)
    &&& (read == Some(RemovalRead::Workspaces)) == (done == 3)
}

/// The fields of a stored row that a search for removals reads.
pub ghost struct StoredRemoval {
    /// The text that is stored at this path.
    pub text: spec_fn(Seq<char>) -> Option<Seq<char>>,
    /// Whether this field is stored, also with null.
    pub stored: spec_fn(Seq<char>) -> bool,
}

pub open spec fn evidence_selected(evidence: RemovalEvidence, row: StoredRemoval, sandbox: Seq<char>) -> bool {
    let names = |path: &'static str| (row.text)(path@) == Some(sandbox);
    &&& names(evidence.parents.0) || names(evidence.parents.1)
        || evidence.parents.2 is Some && names(evidence.parents.2->Some_0)
    &&& evidence.markers is Some ==> (row.stored)(evidence.markers->Some_0.0@) || (row.stored)(evidence.markers->Some_0.1@)
}

pub open spec fn removal_retained(read: RemovalRead, row: StoredRemoval, sandbox: Seq<char>) -> bool {
    if read is ReuseTombstones || read is WorkspaceTombstones {
        ||| (row.text)("sandbox_id"@) == Some(sandbox)
        ||| (row.text)("record.seal.target.sandbox_id"@) == Some(sandbox)
        ||| (row.text)("record.admission.sandbox_id"@) == Some(sandbox)
    } else {
        &&& (row.text)("sandbox_id"@) == Some(sandbox) || (row.text)("record.sandbox_id"@) == Some(sandbox)
        &&& (row.stored)("channel_reuse_cleanup_execution"@) || (row.stored)("owned_workspace_cleanup_admission_v1"@)
    }
}

pub open spec fn removal_evidence_rule(read: RemovalRead, evidence: RemovalEvidence) -> bool {
    forall |row: StoredRemoval, sandbox: Seq<char>| #[trigger] evidence_selected(evidence, row, sandbox) <==> removal_retained(read, row, sandbox)
}

pub open spec fn removal_refusal_rule(
    read: RemovalRead, found: bool, refusal: Option<RemovalRefusal>,
) -> bool {
    let tombstones = read is ReuseTombstones || read is WorkspaceTombstones;
    &&& (refusal is None) == !found
    &&& (refusal == Some(RemovalRefusal::Unavailable)) == (found && tombstones)
    &&& (refusal == Some(RemovalRefusal::Conflict)) == (found && !tombstones)
}

pub open spec fn start_refusal_rule(boxed: Option<BoxedRefusal>, refusal: StartRefusal) -> bool {
    (refusal is Conflict) == (boxed == Some(BoxedRefusal::Conflict))
}

pub open spec fn cleanup_next_rule(result: CleanupResult, next: CleanupNext) -> bool {
    &&& (next is Commit) == (result is BodyApplied)
    &&& (next is Complete) == (result is Committed)
    &&& (next is Retry) == (result is CommitAborted
        || (result matches CleanupResult::StartFailed { transient } && transient)
        || (result matches CleanupResult::BodyFailed { transient } && transient))
}

pub open spec fn cleanup_aborts_rule(result: CleanupResult, aborts: bool) -> bool {
    aborts == (result is BodyRefused || result is BodyFailed)
}

} // verus!
