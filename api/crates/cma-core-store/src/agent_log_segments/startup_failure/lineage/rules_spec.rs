verus! {

pub open spec fn startup_refusal_admission_rule(kind: MajorOpKind, phase: OpExecPhase, untouched: bool, admitted: bool) -> bool {
    admitted == (kind is StartAgent && phase is Executing && untouched)
}

pub open spec fn startup_operation_rule(stored: &LeaseObservation<'_>, claimed: &LeaseObservation<'_>, same: bool) -> bool {
    same <==> {
        &&& (stored.id@, stored.owner@) == (claimed.id@, claimed.owner@)
        &&& stored.kind == claimed.kind && stored.phase == claimed.phase
        &&& (stored.fence, stored.origin, stored.deadline_ms) == (claimed.fence, claimed.origin, claimed.deadline_ms)
    }
}

#[verifier::prophetic]
pub open spec fn startup_unopened_rule<E, F: FnOnce() -> Result<bool, E>>(
    untouched: bool, stored: Option<&LeaseObservation<'_>>, claimed: &LeaseObservation<'_>, same_record: F, unopened: Result<bool, E>,
) -> bool {
    if untouched && (stored matches Some(stored) && startup_operation_rule(stored, claimed, true)) {
        same_record.ensures((), unopened)
    } else {
        unopened matches Ok(unopened) && !unopened
    }
}

pub open spec fn parent_names<R, H>(parents: &ParentIdentity<'_, R, H>) -> ((Seq<char>, Seq<char>), (Seq<char>, Seq<char>, Seq<char>), (Option<u64>, Option<u64>, u64)) {
    ((parents.sandbox@, parents.sandbox_created@), (parents.workspace@, parents.workspace_name@, parents.workspace_created@),
        (parents.sandbox_fence, parents.workspace_fence, parents.generation))
}

#[verifier::prophetic]
pub open spec fn startup_parent_identity_rule<R, H, FR: FnOnce(&R, &R) -> bool, FH: FnOnce(&H, &H) -> bool>(
    held: &ParentIdentity<'_, R, H>, claimed: &ParentIdentity<'_, R, H>, same: (FR, FH), matches: bool,
) -> bool {
    if matches {
        &&& parent_names(held) == parent_names(claimed)
        &&& held.runtime matches Some(own) && claimed.runtime matches Some(other) && same.0.ensures((own, other), true)
        &&& same.1.ensures((held.home, claimed.home), true)
    } else {
        ||| parent_names(held) != parent_names(claimed)
        ||| held.runtime is None || claimed.runtime is None
        ||| same.0.ensures((held.runtime->Some_0, claimed.runtime->Some_0), false)
        ||| same.1.ensures((held.home, claimed.home), false)
    }
}

/// The Workspace belongs to the owner of the Agent, and its commit is the one of the Worktree.
pub open spec fn lineage_holds(lineage: &Lineage<'_>) -> bool {
    lineage.owner@ == lineage.agent_owner@
        && (lineage.base@ == ""@ || (lineage.commit matches Some(commit) && commit@ == lineage.base@))
}

#[verifier::prophetic]
pub open spec fn startup_found_parents_rule<P, F: FnOnce(&P, &P) -> bool>(
    found: Option<(&Lineage<'_>, &P)>, refused: Option<&P>, same: F, step: LineageStep,
) -> bool {
    match found {
        Some((lineage, _)) if !lineage.claimed_parents => step is Keep,
        Some((lineage, parents)) if !lineage_holds(lineage) => match refused {
            None => step is Reject,
            Some(refused) => (step is Reject && same.ensures((refused, parents), true))
                || (step is Conflict && same.ensures((refused, parents), false)),
        },
        _ => if refused is Some { step is Conflict } else { step is Keep },
    }
}

#[verifier::prophetic]
pub open spec fn startup_waiting_command_rule<R, F: FnOnce(&R, &R) -> bool>(
    stored: &StartedCommand<'_, R>, claimed: &StartedCommand<'_, R>, pending: bool, same: F, waits: bool,
) -> bool {
    let held = match (stored.hold, claimed.hold) {
        (None, None) => true,
        (Some(stored), Some(claimed)) => stored@ == claimed@,
        _ => false,
    };
    match (stored.receipt, claimed.receipt) {
        (None, None) => waits == held,
        (Some(own), Some(other)) => if waits { held && pending && same.ensures((own, other), true) }
            else { !held || !pending || same.ensures((own, other), false) },
        _ => !waits,
    }
}

#[verifier::prophetic]
pub open spec fn startup_refusal_end_rule<E, F: FnOnce(&E) -> bool>(
    written: Result<bool, E>, conflicting: F, attempt: usize, attempts: usize, end: ScopeAnswer<RefusalEnd<E>>,
) -> bool {
    match written {
        Ok(true) => end == ScopeAnswer::IfCurrent { current: RefusalEnd::<E>::Commit, lapsed: RefusalEnd::<E>::Keep },
        Ok(false) => end == ScopeAnswer::Final(RefusalEnd::<E>::Keep),
        Err(error) => {
            ||| end == ScopeAnswer::Final(RefusalEnd::Repeat(error)) && attempt + 1 < attempts && conflicting.ensures((&error,), true)
            ||| end == ScopeAnswer::Final(RefusalEnd::Fail(error)) && (attempt + 1 >= attempts || conflicting.ensures((&error,), false))
        },
    }
}

}
