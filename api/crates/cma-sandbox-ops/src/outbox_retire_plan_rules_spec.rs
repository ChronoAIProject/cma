verus! {

pub open spec fn mint_guard_transfer_route_rule(
    status: OutboxStatus, guard: ObservedMintGuard<'_>, original_mint: bool,
    retirement: RetirementPlanLink<'_>, route: MintGuardTransferRoute,
) -> bool {
    let fresh = status is GuardPending && guard is Unresolved;
    let no_reservation = status is Settled && !original_mint
        && (guard matches ObservedMintGuard::NeverReserved(link)
            && (link is None || (link.unwrap().operation@ == retirement.operation@
                && link.unwrap().fence == retirement.fence)));
    let rollback = original_mint && !(status is GuardPending) && guard is RollbackActivated;
    let cleared = status is Settled && guard is ClearedOnSuccess;
    let transferred = status is Settled && guard is Transferred;
    match route {
        MintGuardTransferRoute::Fresh => fresh,
        MintGuardTransferRoute::Preserve => no_reservation || rollback,
        MintGuardTransferRoute::WriteSuccessor => cleared && original_mint,
        MintGuardTransferRoute::MissingSuccessfulMint => cleared && !original_mint,
        MintGuardTransferRoute::FallBack => transferred,
        MintGuardTransferRoute::Superseded => !(fresh || no_reservation || rollback || cleared || transferred),
    }
}

pub open spec fn fresh_guard_transfer_rule(
    preempted: bool, original_mint: bool, write_fence: u64, retire_fence: u64, route: FreshGuardTransfer,
) -> bool {
    let next = retire_fence as int == write_fence as int + 1;
    match route {
        FreshGuardTransfer::FallBack => preempted,
        FreshGuardTransfer::Superseded => !preempted && !next,
        FreshGuardTransfer::Transfer => !preempted && next && original_mint,
        FreshGuardTransfer::NeverReserved => !preempted && next && !original_mint,
    }
}

pub open spec fn retirement_target_route_rule(
    key: &str, guarded: Option<RetirementMintTarget<'_>>, candidate: Option<RetirementMintTarget<'_>>, route: RetirementTargetRoute,
) -> bool {
    let guard_key = candidate is Some && candidate.unwrap().operation@ == key@;
    let exact = guarded is Some && candidate is Some
        && guarded.unwrap().operation@ == candidate.unwrap().operation@
        && guarded.unwrap().provider@ == candidate.unwrap().provider@
        && guarded.unwrap().digest@ == candidate.unwrap().digest@;
    match route {
        RetirementTargetRoute::Preserve => !guard_key,
        RetirementTargetRoute::AlreadyGuarded => guard_key && exact,
        RetirementTargetRoute::Conflict => guard_key && !exact,
    }
}

pub open spec fn pending_retirement_plan_rule(
    count: usize, seal: bool, parent: bool, known: bool, route: PendingRetirementPlan,
) -> bool {
    let pending = count > 0 || seal;
    match route {
        PendingRetirementPlan::Empty => !pending,
        PendingRetirementPlan::Validate => pending && parent && known,
        PendingRetirementPlan::FallBack => pending && (!parent || !known),
    }
}

pub open spec fn retirement_parent_scope_rule(
    origin: RetirementOriginIdentity<'_>, parent: Option<&str>, scope: RetirementParentScope,
) -> bool {
    let sandbox = origin.kind is Sandbox;
    let exact = parent is Some && parent.unwrap()@ == origin.resource@;
    match scope {
        RetirementParentScope::InvalidResource => !sandbox,
        RetirementParentScope::Superseded => sandbox && !exact,
        RetirementParentScope::Current => sandbox && exact,
    }
}

pub open spec fn retirement_guard_lineage_rule(
    source: RetirementOriginIdentity<'_>, retirement: RetirementOriginIdentity<'_>,
    write: u64, admitted_fence: u64, owner_slot_released: Option<bool>, admitted: bool,
) -> bool {
    admitted <==> (source.kind == retirement.kind && source.resource@ == retirement.resource@
        && source.owner@ == retirement.owner@ && source.sandbox@ == retirement.sandbox@
        && write < admitted_fence && owner_slot_released == Some(true))
}

pub open spec fn retirement_seal_selection_rule<S>(
    kind: cma_types::CompensationDebtKind, seal: Option<S>, result: (Option<S>, Option<S>),
) -> bool {
    let (consume, retain) = result;
    &&& (consume == seal && retain is None) || (consume is None && retain == seal)
    &&& (consume is Some) <==> (seal is Some && kind is CredentialRevoke)
}

pub open spec fn retirement_key_conflict_rule(known: bool, planned: bool, conflict: bool) -> bool {
    !conflict <==> !known && !planned
}

pub open spec fn retirement_successor_write_rule(observed: Option<bool>, route: RetirementSuccessorWrite) -> bool {
    observed == match route {
        RetirementSuccessorWrite::Write => None,
        RetirementSuccessorWrite::Keep => Some(true),
        RetirementSuccessorWrite::Conflict => Some(false),
    }
}

pub open spec fn retire_guard_insert_rule(targets: usize, known: bool, route: RetireGuardInsert) -> bool {
    match route {
        RetireGuardInsert::None => targets == 0,
        RetireGuardInsert::Insert => targets > 0 && !known,
        RetireGuardInsert::FallBack => targets > 0 && known,
    }
}

pub open spec fn retirement_write_slot<W>(write: Option<W>) -> Seq<W> {
    match write {
        None => Seq::empty(),
        Some(value) => seq![value],
    }
}

pub open spec fn retirement_guard_write_order_rule<W>(
    link: Option<W>, insert: Option<W>, resolution: Option<W>, writes: Vec<W>,
) -> bool {
    writes@ =~= retirement_write_slot(link) + retirement_write_slot(insert) + retirement_write_slot(resolution)
}

pub open spec fn retirement_prefetched_guard_rule<P, G, K>(
    parent: Option<P>, guard: Option<G>, keys: Option<K>, result: Option<(P, G, K)>,
) -> bool {
    match result {
        None => parent is None || guard is None || keys is None,
        Some((p, g, k)) => parent == Some(p) && guard == Some(g) && keys == Some(k),
    }
}

pub open spec fn retirement_finished_batch_rule<W>(
    unused_seal: bool, writes: Vec<W>, plan: Option<Vec<W>>,
) -> bool {
    match plan {
        None => unused_seal,
        Some(batch) => !unused_seal && batch@ == writes@,
    }
}

}
