verus! {

/// This check has at most one answer for this value.
#[verifier::prophetic]
pub open spec fn one_judgement<A, F: FnOnce(A) -> bool>(check: F, value: A) -> bool {
    !(check.ensures((value,), true) && check.ensures((value,), false))
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(&A, &A) -> bool>(same: F, left: &A, right: &A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The status moved from another one to this one.
pub open spec fn becomes_active(event: AggregateEvent) -> bool {
    match event {
        AggregateEvent::StatusChanged { from, to } => !(from is Active) && to is Active,
        AggregateEvent::WorkspaceReady | AggregateEvent::Other => false,
    }
}

pub open spec fn commit_wakes_rule(change: AggregateChange, retires: bool, wakes: CommitWakes) -> bool {
    match change {
        AggregateChange::Children => wakes == (CommitWakes { sandbox: retires, agents: false, workspaces: false }),
        AggregateChange::Sandbox { has_operation, status, key_delivered, event } => {
            &&& wakes.sandbox <==> retires || has_operation
            &&& wakes.workspaces <==> becomes_active(event) && key_delivered && status is Active
            &&& wakes.agents == wakes.workspaces
        },
        AggregateChange::Workspace { names_runtime, status, event } => {
            &&& wakes.sandbox <==> retires || names_runtime
            &&& wakes.agents <==> event is WorkspaceReady && status is Ready
            &&& !wakes.workspaces
        },
    }
}

/// A failed launch provisions again.
pub open spec fn provisions_again(event: AggregateEvent) -> bool {
    match event {
        AggregateEvent::StatusChanged { from, to } => from is Failed && to is Provisioning,
        AggregateEvent::WorkspaceReady | AggregateEvent::Other => false,
    }
}

pub open spec fn measured_repair_rule(
    origin: AggregateOrigin, status: SandboxStatus, event: AggregateEvent, measured: bool,
) -> bool {
    measured <==> provisions_again(event) && status is Provisioning && origin is Trigger
}

pub open spec fn save_payer_rule<L, P>(
    origin: AggregateOrigin, status: SandboxStatus, event: AggregateEvent, launch: L, revival: Option<P>, payer: SavePayer<L, P>,
) -> bool {
    if measured_repair_rule(origin, status, event, true) {
        payer == SavePayer::<L, P>::Launch(launch)
    } else {
        match revival {
            Some(proof) => payer == SavePayer::<L, P>::Command(proof),
            None => payer is Nobody,
        }
    }
}

#[verifier::prophetic]
pub open spec fn body_failure_rule<D, F: FnOnce(D) -> bool>(failure: Option<D>, repeatable: F, result: PhaseResult) -> bool {
    match failure {
        None => result is Refused,
        Some(error) => {
            ||| result == (PhaseResult::WriteFailed { transient: true }) && repeatable.ensures((error,), true)
            ||| result == (PhaseResult::WriteFailed { transient: false }) && repeatable.ensures((error,), false)
        },
    }
}

#[verifier::prophetic]
pub open spec fn stored_row_rule<T, F: FnOnce(&T, &T) -> bool>(stored: Option<&T>, written: &T, same: F, confirmed: bool) -> bool {
    if confirmed {
        stored is Some && same.ensures((stored->0, written), true)
    } else {
        stored is None || same.ensures((stored->0, written), false)
    }
}

pub open spec fn aggregate_refusal_rule(result: PhaseResult, refusal: AggregateRefusal) -> bool {
    refusal is Unresolved <==> result is CommitFailed || result is CommitUnknown
}

pub open spec fn seal_wakes_rule(seal: Option<SealAnswer<'_>>, wakes: bool) -> bool {
    wakes <==> seal is Some && seal->0 is Sealed
}

pub open spec fn readback_next_rule(part: FoundPart, next: ReadbackNext) -> bool {
    match part {
        FoundPart::Repair(found) => next == (if found { ReadbackNext::Command } else { ReadbackNext::Missing }),
        FoundPart::Command(found) => next == (if found { ReadbackNext::Rows } else { ReadbackNext::Missing }),
        FoundPart::Rows(found) => next == (if found { ReadbackNext::Event } else { ReadbackNext::Missing }),
        FoundPart::Event { found, sealed } => {
            &&& next is Seal <==> sealed && found
            &&& next is Confirmed <==> !sealed && found
            &&& next is Missing <==> !found
        },
        FoundPart::Seal(found) => next == (if found { ReadbackNext::Confirmed } else { ReadbackNext::Missing }),
    }
}

#[verifier::prophetic]
pub open spec fn stored_children_rule<W, A, F: FnOnce(&W, &W) -> bool, G: FnOnce(&A, &A) -> bool>(
    worktree: (Option<&W>, &W), same_worktree: F, agent: (Option<&A>, &A), same_agent: G, stored: bool,
) -> bool {
    exists |first: bool| #[trigger] stored_row_rule(worktree.0, worktree.1, same_worktree, first)
        && if first { stored_row_rule(agent.0, agent.1, same_agent, stored) } else { !stored }
}

} // verus!
