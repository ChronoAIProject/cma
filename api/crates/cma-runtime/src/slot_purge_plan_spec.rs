use crate::enforcement::same_bytes;

verus! {

pub open spec fn same_purge_worktree(current: PurgeWorktree<'_>, target: PurgeWorktree<'_>) -> bool {
    same_bytes(current.workspace@, target.workspace@) && same_bytes(current.name@, target.name@)
}

pub open spec fn purge_binding_rule<D>(current: PurgeWorktree<'_>, target: Option<PurgeWorktree<'_>>, retained: Option<PurgeRetained<'_, D>>, fence: u64, choice: PurgeBinding<'_, D>) -> bool {
    let different = target matches Some(worktree) && !same_purge_worktree(current, worktree);
    let successor = retained matches Some(refusal) && fence > refusal.fence
        && (target matches Some(worktree) && same_bytes(current.workspace@, worktree.workspace@));
    &&& (choice is UseCurrent) <==> (!different && retained is None)
    &&& (choice is TreatAsUnbound) <==> (different && successor)
    &&& (choice is Refuse) <==> (different && !successor)
    &&& choice matches PurgeBinding::CheckoutRetained(operation, detail)
        ==> retained matches Some(refusal) && operation@ == refusal.operation@ && detail == refusal.detail
}

pub open spec fn purge_inspection_rule<B, W>(bound: &Option<B>, target: Option<W>, inspect: Option<W>) -> bool {
    &&& bound is Some ==> inspect is None
    &&& bound is None ==> inspect == target
}

pub open spec fn purge_check_present_rule<M, W>(observed: Option<M>, target: W, check: Option<W>) -> bool {
    &&& (check is None) <==> observed is None
    &&& check matches Some(selected) ==> selected == target
}

pub open spec fn purge_absence_result_rule<R>(observed: Result<bool, R>, next: PurgeAbsence<R>) -> bool {
    &&& (next is Continue) <==> observed == Ok(true)
    &&& (next is Refuse) <==> observed == Ok(false)
    &&& next matches PurgeAbsence::Fenced(refusal) ==> observed == Err(refusal)
}

pub open spec fn purge_preflight_rule<P, S>(permit: &P, slot: &S, steps: [PurgePreflight<'_, P, S>; 2]) -> bool {
    &&& steps@[0] == PurgePreflight::CheckPublication(permit)
    &&& steps@[1] == PurgePreflight::StopWriter(permit, slot)
}

pub open spec fn purge_conflict_binding_rule<T>(binding: Option<(T, bool)>, continue_purge: Option<T>) -> bool {
    &&& (continue_purge is Some) <==> (binding matches Some((_, pending)) && pending)
    &&& continue_purge matches Some(record) ==> binding == Some((record, true))
}

pub open spec fn purge_artifact_rule<B, O, S>(binding: Option<B>, operation: O, slot: S, action: PurgeArtifact<B, O, S>) -> bool {
    &&& action matches PurgeArtifact::Trash(record, owner) ==> binding == Some(record) && owner == operation
    &&& action matches PurgeArtifact::InspectHome(current) ==> binding is None && current == slot
}

pub open spec fn purge_unbound_home_rule<M>(home: Option<M>, clear: bool) -> bool {
    clear <==> home is None
}

pub open spec fn purge_receipt_rule<O, S>(operation: O, slot: S, receipt: PurgeReceipt<O, S>) -> bool {
    &&& receipt.operation == operation
    &&& receipt.slot == slot
    &&& receipt.live_processes == 0
}

pub open spec fn purge_pending_conflict_rule(pending: bool, requested: Option<&[u8]>, recorded: &[u8], selected: bool) -> bool {
    selected <==> (pending && (requested is None || (requested matches Some(workspace) && same_bytes(workspace@, recorded@))))
}

pub open spec fn purge_read_pending_rule<T, E>(observed: Result<Option<T>, E>, selected: Option<T>) -> bool {
    &&& observed matches Ok(binding) ==> selected == binding
    &&& observed is Err ==> selected is None
}

pub open spec fn purge_pending_directory_rule<N>(directory: bool, name: N, action: Option<N>) -> bool {
    &&& directory ==> action == Some(name)
    &&& !directory ==> action is None
}

pub open spec fn purge_checkout_adoption_rule(observed: Option<(&[u8], bool)>, operation: &[u8], matched: bool) -> bool {
    matched <==> (observed is None || (observed matches Some((owner, populated)) && !populated && same_bytes(owner@, operation@)))
}

pub open spec fn purge_checkout_home_rule<T>(retained: &Option<T>, inspect: bool) -> bool {
    inspect <==> retained is None
}

pub open spec fn purge_checkout_retained_rule<R, D>(observed: Result<(), R>, detail: D, action: Result<D, R>) -> bool {
    &&& observed is Ok ==> action == Ok(detail)
    &&& observed matches Err(refusal) ==> action == Err(refusal)
}

pub open spec fn purge_checkout_identity_rule(current: CheckoutIdentity<'_>, expected: CheckoutIdentity<'_>, usage: CheckoutUse<'_>, admit: bool) -> bool {
    admit <==> (same_bytes(current.operation@, expected.operation@)
        && same_bytes(current.workspace@, expected.workspace@)
        && same_purge_worktree(current.worktree, expected.worktree)
        && !usage.registered && !usage.conversation && !usage.writer
        && purge_checkout_adoption_rule(usage.adoption, current.operation, true))
}

}
