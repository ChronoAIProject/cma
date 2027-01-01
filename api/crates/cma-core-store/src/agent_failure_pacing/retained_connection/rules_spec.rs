use crate::agent_inspection_park::rules::inspection_park_same_rule;

verus! {

pub open spec fn retry_owner_rule(owner: Option<&str>, agent: &str, result: bool) -> bool {
    result <==> (owner matches Some(owner) ==> owner@ == agent@)
}

pub open spec fn retry_candidate_rule(
    deleted: bool, current: Option<RetryCandidate>, expected: &RetryCandidate, result: bool,
) -> bool {
    result <==> {
        &&& !deleted && current is Some && current->0.recovery_eligible && expected.recovery_eligible
        &&& current->0.agent@ == expected.agent@
        &&& current->0.sandbox@ == expected.sandbox@
        &&& current->0.conversation@ == expected.conversation@
        &&& current->0.runtime_generation == expected.runtime_generation
        &&& current->0.revision == expected.revision
        &&& current->0.active_work == expected.active_work
        &&& current->0.guidance_revision == expected.guidance_revision
        &&& current->0.context_eligible == expected.context_eligible
    }
}

pub open spec fn retry_lineage_rule(lineage: &RetryLineage, result: bool) -> bool {
    result <==> {
        &&& lineage.sandbox_owner@ == lineage.owner@
        &&& lineage.workspace_owner@ == lineage.owner@
        &&& lineage.workspace_sandbox@ == lineage.sandbox@
        &&& lineage.worktree_owner@ == lineage.owner@
        &&& lineage.worktree_sandbox@ == lineage.sandbox@
        &&& lineage.worktree_workspace@ == lineage.workspace@
        &&& lineage.worktree_agent matches Some(agent) && agent@ == lineage.agent@
    }
}

pub open spec fn retry_parents_rule(
    sandbox: SandboxStatus, workspace: WorkspaceStatus, worktree: WorktreeStatus, result: bool,
) -> bool {
    result <==> sandbox is Active && workspace is Ready && worktree is Ready
}

pub open spec fn retry_revisions_rule(stored: &RetryRevisions, observed: &RetryRevisions, result: bool) -> bool {
    result <==> {
        &&& stored.agent == observed.agent
        &&& stored.command_generation == observed.command_generation
        &&& stored.sandbox == observed.sandbox
        &&& stored.workspace == observed.workspace
        &&& stored.worktree == observed.worktree
    }
}

pub open spec fn retry_held_rule(
    stored: Option<StoredRetry>, observed: &RetryRevisions, now: u64, result: Option<u64>,
) -> bool {
    let held = {
        &&& stored is Some && retry_revisions_rule(&stored->0.revisions, observed, true)
        &&& stored->0.until matches Some(until) && now < until && until - now <= 300
    };
    result == if held { stored->0.until } else { None::<u64> }
}

pub open spec fn retry_step_rule(
    stored: Option<StoredRetry>, class: &str, observed: &RetryRevisions, base: u64, result: RetryStep,
) -> bool {
    let counted = stored is Some && stored->0.class@ == class@
        && retry_revisions_rule(&stored->0.revisions, observed, true);
    &&& result.attempts as int == if !counted { 1 }
        else if stored->0.attempts < u32::MAX { stored->0.attempts + 1 }
        else { u32::MAX as int }
    &&& result.repeats as int == if !counted { 0 }
        else if stored->0.repeats < 4 { stored->0.repeats + 1 }
        else { 4 }
    &&& result.base as int == if base < 1 { 1 } else if base > 300 { 300 } else { base as int }
}

pub open spec fn retained_inspection_rule(parking: bool, operation: bool, result: bool) -> bool {
    result <==> parking && !operation
}

pub open spec fn retained_observation_rule(
    connection: bool, runtime: bool, park: bool, result: RetainedObservation,
) -> bool {
    match result {
        RetainedObservation::Captured => connection && runtime,
        RetainedObservation::Corrupt => !(connection && runtime) && park,
        RetainedObservation::Absent => !(connection && runtime) && !park,
    }
}

#[verifier::prophetic]
pub open spec fn requeued_review_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    park: &RequeuedReview<'a, T>, equal: F, result: bool,
) -> bool {
    exists |accepted: bool, tried: bool| {
        &&& #[trigger] equal.ensures((park.review, park.accepted), accepted)
        &&& #[trigger] equal.ensures((park.requeued, park.tried), tried)
        &&& (result <==> park.retry && accepted && !tried)
    }
}

#[verifier::prophetic]
pub open spec fn retained_settled_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    current: &RetainedReview<'a, T>, expected: &RetainedReview<'a, T>, equal: F, result: bool,
) -> bool {
    exists |connection: bool, binding: bool| {
        &&& #[trigger] inspection_park_same_rule(
            &ParkPair { stored: current.connection, current: expected.connection }, equal, connection)
        &&& #[trigger] equal.ensures((current.binding, expected.binding), binding)
        &&& (result <==> (current.id == expected.id ==> connection && binding && current.confirmed))
    }
}

pub open spec fn refusal_owner_rule(admitted: &RetryOwner, refused: &RetryOwner, result: bool) -> bool {
    result <==> {
        &&& admitted.agent@ == refused.agent@
        &&& admitted.instance@ == refused.instance@
        &&& admitted.epoch == refused.epoch
        &&& admitted.protocol == refused.protocol
    }
}

pub open spec fn unknown_retry_rule(named: bool, stored: bool, result: bool) -> bool {
    result <==> named && stored
}

pub open spec fn captured_field_rule(present: bool, result: CapturedField) -> bool {
    match result {
        CapturedField::SameValue => present,
        CapturedField::StillAbsent => !present,
    }
}

pub open spec fn parent_fence_range_rule(result: ParentFenceRange) -> bool {
    &&& result.stored_type@ == "long"@
    &&& result.from == 0
    &&& result.below == i64::MAX
}

pub open spec fn park_readback_rule<T>(stored: StoredPark<T>, result: ParkReadback<T>) -> bool {
    &&& result is Settled <==> stored is Missing
    &&& result is Corrupt <==> stored is Other
    &&& stored matches StoredPark::Document(park) ==> result == ParkReadback::Compare(park)
}

pub open spec fn marker_clear_rule<T>(prior: Option<&T>, result: bool) -> bool {
    match prior { Some(_) => result, None => !result }
}

pub open spec fn connection_refusal_name_rule(refusal: ConnectionRetryRefusal, name: &str) -> bool {
    name@ == match refusal {
        ConnectionRetryRefusal::RuntimeUnavailable => "agent_runtime_unavailable"@,
        ConnectionRetryRefusal::ParentNotReady => "agent_parent_not_ready"@,
    }
}

}
