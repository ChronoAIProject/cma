verus! {

/// The comparison gives at most one answer for the two values it is asked about.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    forall|a: bool, b: bool| same.ensures((left, right), a) && same.ensures((left, right), b) ==> a == b
}

#[verifier::prophetic]
pub open spec fn agent_unchanged_rule<A, F: FnOnce(&A, &A) -> bool>(stored: &A, read: &A, expected_revision: u64, revision: u64, same: F, unchanged: bool) -> bool {
    unchanged <==> same.ensures((stored, read), true) && expected_revision == revision
}

pub open spec fn publication_start_rule(kind: AgentPublicationKind, stored_fence: Option<i64>, starts: bool) -> bool {
    starts <==> kind is PauseAdmission || kind is UpdateAdmission || (stored_fence is Some && stored_fence->0 > 0)
}

pub open spec fn admission_publication_rule(kind: MajorOpKind, publication: Option<AgentPublicationKind>) -> bool {
    &&& kind is PauseSandbox ==> publication == Some(AgentPublicationKind::PauseAdmission)
    &&& kind is UpdateSandboxImage ==> publication == Some(AgentPublicationKind::UpdateAdmission)
    &&& !(kind is PauseSandbox || kind is UpdateSandboxImage) ==> publication is None
}

pub open spec fn attachment_change_rule<A>(attachment: Option<Option<A>>, change: AttachmentChange<A>) -> bool {
    match attachment {
        None => change is Keep,
        Some(Some(named)) => change == AttachmentChange::Set(named),
        Some(None) => change is Clear,
    }
}

pub open spec fn settled_lease_rule<M, L>(marker: Option<&M>, lease: Option<L>, bound: SettledLease<L>) -> bool {
    &&& bound is Open <==> marker is None
    &&& bound is Missing <==> marker is Some && lease is None
    &&& marker is Some && lease is Some ==> bound == SettledLease::Exact(lease->0)
}

pub open spec fn publication_order_rule<F>(segments: Option<F>, after: bool) -> bool {
    after <==> segments is None
}

pub open spec fn child_fenced_rule(written: PreemptionOutcome, planned: u64, fenced: bool) -> bool {
    fenced <==> written == (PreemptionOutcome::Applied { fence: planned })
}

pub open spec fn agent_write_rule(outcome: TransitionOutcome, applied: bool) -> bool {
    applied <==> outcome is Applied
}

pub open spec fn attachment_write_rule(matched: u64, outcome: Option<TransitionOutcome>) -> bool {
    &&& matched == 1 ==> outcome == Some(TransitionOutcome::Applied)
    &&& matched != 1 ==> outcome is None
}

pub open spec fn attachment_miss_rule(fence: FenceCheck, outcome: TransitionOutcome) -> bool {
    &&& fence is StaleFence ==> outcome is StaleFence
    &&& !(fence is StaleFence) ==> outcome is Superseded
}

pub open spec fn leaseless_owner_rule(stored: Option<&str>, owner: &str, owned: bool) -> bool {
    owned <==> stored is Some && (stored->0)@ == owner@
}

pub open spec fn leaseless_agents_rule(count: usize, capacity: u32, next: LeaselessAgents) -> bool {
    &&& count > capacity ==> next is TooMany
    &&& count == 0 ==> next is Empty
    &&& 0 < count <= capacity ==> next is Fence
}

} // verus!
