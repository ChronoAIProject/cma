verus! {

/// The late check has at most one result.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// This check has at most one answer for this value.
#[verifier::prophetic]
pub open spec fn one_judgement<A, F: FnOnce(A) -> bool>(check: F, value: A) -> bool {
    !(check.ensures((value,), true) && check.ensures((value,), false))
}

pub open spec fn rolled_back_create_rule(create: RolledBackCreate<'_>, own: bool) -> bool {
    own <==> create.sandbox_id@ == create.parent_id@ && create.parent_status is Provisioning
        && (create.kind is ClaimPreparedSandbox <==> create.has_startup)
}

pub open spec fn create_failure_rule(cause: RollbackCause, failure: (&'static str, &'static str)) -> bool {
    match cause {
        RollbackCause::Deadline =>
            failure.0@ == "sandbox_create_timeout"@ && failure.1@ == "Sandbox creation did not complete"@,
        RollbackCause::EffectRefused =>
            failure.0@ == "sandbox_create_refused"@ && failure.1@ == "Sandbox creation did not complete"@,
        RollbackCause::CreateCredentialExpiry =>
            failure.0@ == "terminal_security"@
                && failure.1@ == "The managed Sandbox credential expires within the safety margin"@,
    }
}

pub open spec fn no_home_mark_rule<H>(home: Option<&H>, mark: Option<bool>) -> bool {
    mark == if home is None { Some(true) } else { None }
}

pub open spec fn slot_release_rule(release: SlotRelease<'_>, own: bool) -> bool {
    own <==> release.resource is Sandbox && release.phase is FencingRollback
        && (release.kind is ProvisionSandbox || release.kind is ClaimPreparedSandbox)
        && release.operation_id@.len() > 0 && 0 < release.origin_fence <= release.fence
}

pub open spec fn parent_check_rule(status: SandboxStatus, check: ParentCheck) -> bool {
    check == if status is Provisioning { ParentCheck::CompareAndLock } else { ParentCheck::ReadReceipt }
}

pub open spec fn reads_origin<O, R, H>(
    stored: &ObservedParent<'_, O, R, H>, observed: &ObservedParent<'_, O, R, H>,
) -> bool {
    stored.owner@ == observed.owner@
}

#[verifier::prophetic]
pub open spec fn reads_runtime<O, R, H, FO: FnOnce(&O, &O) -> bool>(
    stored: &ObservedParent<'_, O, R, H>, observed: &ObservedParent<'_, O, R, H>, same_origin: FO,
) -> bool {
    reads_origin(stored, observed) && same_origin.ensures((stored.origin, observed.origin), true)
        && stored.revision == observed.revision
}

#[verifier::prophetic]
pub open spec fn reads_home<O, R, H, FO: FnOnce(&O, &O) -> bool, FR: FnOnce(&R, &R) -> bool>(
    stored: &ObservedParent<'_, O, R, H>, observed: &ObservedParent<'_, O, R, H>, same_origin: FO, same_runtime: FR,
) -> bool {
    reads_runtime(stored, observed, same_origin) && same_runtime.ensures((stored.runtime, observed.runtime), true)
}

#[verifier::prophetic]
pub open spec fn parent_unchanged_rule<
    O, R, H, FO: FnOnce(&O, &O) -> bool, FR: FnOnce(&R, &R) -> bool, FH: FnOnce(&H, &H) -> bool,
>(
    stored: &ObservedParent<'_, O, R, H>, observed: &ObservedParent<'_, O, R, H>,
    same_origin: FO, same_runtime: FR, same_home: FH, same: bool,
) -> bool {
    let named = stored.owner@ == observed.owner@ && stored.revision == observed.revision;
    if same {
        &&& named
        &&& same_origin.ensures((stored.origin, observed.origin), true)
        &&& same_runtime.ensures((stored.runtime, observed.runtime), true)
        &&& same_home.ensures((stored.home, observed.home), true)
    } else {
        ||| !named
        ||| same_origin.ensures((stored.origin, observed.origin), false)
        ||| same_runtime.ensures((stored.runtime, observed.runtime), false)
        ||| same_home.ensures((stored.home, observed.home), false)
    }
}

pub open spec fn terminal_step_rule(written: Confirmed<()>, step: TerminalStep) -> bool {
    match step {
        TerminalStep::EndChildren => written is Applied,
        TerminalStep::ConfirmReplay => written is Replayed,
        TerminalStep::Return => written is StaleFence || written is Superseded,
    }
}

pub open spec fn end_committed_rule(staged: Option<Confirmed<()>>, committed: bool) -> bool {
    committed <==> staged is Some && staged->0 is Applied
}

pub open spec fn end_notified_rule(ended: Confirmed<()>, notified: bool) -> bool {
    notified <==> ended is Applied || ended is Replayed
}

pub open spec fn reserved_workspace_rule(kind: MajorOpKind, fails: bool) -> bool {
    fails <==> kind is ProvisionSandbox
}

pub open spec fn child_end_rule<S, W>(startup: Option<S>, workspace: Option<W>, end: ChildEnd<S, W>) -> bool {
    end == match (startup, workspace) {
        (Some(startup), _) => ChildEnd::<S, W>::Startup(startup),
        (None, Some(workspace)) => ChildEnd::<S, W>::Workspace(workspace),
        (None, None) => ChildEnd::<S, W>::None,
    }
}

pub open spec fn children_are_named(children: StartupChildren<'_>) -> bool {
    &&& children.workspace_sandbox@ == children.sandbox_id@
    &&& children.workspace_owner@ == children.owner@
    &&& children.worktree_sandbox@ == children.sandbox_id@
    &&& children.worktree_workspace@ == children.workspace_id@
    &&& children.worktree_owner@ == children.owner@
    &&& children.worktree_agent is Some && children.worktree_agent->0@ == children.agent_id@
}

#[verifier::prophetic]
pub open spec fn startup_children_rule<A, E, FA: FnOnce() -> Result<A, E>, FS: FnOnce(&A) -> bool>(
    children: StartupChildren<'_>, stored_agent: FA, same_agent: FS, own: Result<bool, E>,
) -> bool {
    if children_are_named(children) {
        match own {
            Ok(own) => exists|agent: A|
                #[trigger] stored_agent.ensures((), Ok(agent)) && same_agent.ensures((&agent,), own),
            Err(error) => stored_agent.ensures((), Err(error)),
        }
    } else {
        own == Ok::<bool, E>(false)
    }
}

#[verifier::prophetic]
pub open spec fn shared_lease_rule<L, F: FnOnce(&L, &L) -> bool>(
    workspace: &L, worktree: Option<&L>, same: F, shared: bool,
) -> bool {
    match worktree {
        Some(worktree) => same.ensures((worktree, workspace), shared) && !same.ensures((worktree, workspace), !shared),
        None => !shared,
    }
}

pub open spec fn child_ended_rule(outcome: TransitionOutcome, ended: bool) -> bool {
    ended <==> outcome is Applied
}

} // verus!
