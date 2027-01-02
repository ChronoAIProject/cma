verus! {
use cma_operation_runner::fenced_timeout::delete_agent_rules::delete_claim_path_result;

pub open spec fn agent_delete_claim_gate_rule(
    check: DeleteClaimGate<'_>,
    expected_protocol: u32,
    accepted: bool,
) -> bool {
    let exact = match check {
        DeleteClaimGate::Scan { limit, buckets, protocol } =>
            limit > 0 && buckets > 0 && protocol == expected_protocol,
        DeleteClaimGate::Candidate { in_scope, protocol } =>
            in_scope && protocol == expected_protocol,
        DeleteClaimGate::Owner { observed, agent, member, protocol } => {
            observed matches Some(owner)
                && (owner.agent@, owner.member@, owner.protocol) == (agent@, member@, protocol)
                && owner.epoch > 0
        },
        DeleteClaimGate::Written(count) => count == 1,
    };
    accepted == exact
}

pub open spec fn agent_delete_claim_park_rule<T>(
    observed: DeleteClaimPark<T>, previous: u64, next: u64, write: DeleteClaimParkWrite<T>,
) -> bool {
    &&& (write is Hold <==> observed is Hold)
    &&& (write is KeepProof <==> observed is Proceed && previous == next)
    &&& (write is ClearProof <==> observed is Proceed && previous != next)
    &&& (write is WriteRetry <==> observed is Retry)
    &&& (write matches DeleteClaimParkWrite::WriteRetry(marker) ==>
        observed matches DeleteClaimPark::Retry(original) && marker == original)
}

pub open spec fn agent_delete_empty_journal(markers: Seq<bool>, arrays: Seq<Option<usize>>) -> bool {
    (forall |i: int| 0 <= i < markers.len() ==> !#[trigger] markers[i])
        && (forall |i: int| 0 <= i < arrays.len() ==> #[trigger] arrays[i] == Some(0usize))
}

pub open spec fn agent_delete_undispatched_rule(
    snapshot: DeleteUndispatched<'_>, eligible: bool,
) -> bool {
    let profile = snapshot.workspace_slot matches Some(index)
        && index < snapshot.parent_profiles@.len()
        && (snapshot.parent_profiles@[index as int].id.0@,
            snapshot.parent_profiles@[index as int].revision)
            == (snapshot.workspace_profile@, snapshot.workspace_profile_revision);
    let empty_journal = agent_delete_empty_journal(snapshot.markers@, snapshot.arrays@);
    eligible == (
        (snapshot.agent_origin matches Some(agent)
            && (snapshot.sandbox_origin matches Some(parent) && agent@ == parent@))
        && (snapshot.sandbox_status is Provisioning || snapshot.sandbox_status is Active)
        && profile
        && (snapshot.worktree_status is Creating || snapshot.worktree_status is Failed)
        && snapshot.no_runtime_effects
        && empty_journal
    )
}

pub open spec fn agent_delete_local_finality_rule(
    status: AgentStatus, parent: SandboxStatus, has_runtime: bool, undispatched: bool,
    local: Option<DeleteLocalFinality>,
) -> bool {
    let receiver = delete_claim_path_result(parent, has_runtime, undispatched, DeleteClaimPath::Receiver);
    &&& (local is None <==> !(status is Deleting) || receiver)
    &&& (local matches Some(finality) ==> {
        &&& status is Deleting
        &&& delete_claim_path_result(parent, has_runtime, undispatched, finality.path)
        &&& (finality.path is Offline && finality.receipt_kind@ == "offline"@
            || finality.path is Undispatched && finality.receipt_kind@ == "undispatched"@)
    })
}

pub open spec fn agent_delete_local_write_rule<T, E>(
    write: Result<(DeleteLocalWrite, Option<T>), E>, action: DeleteLocalPublication<T, E>,
) -> bool {
    let applied = write matches Ok((DeleteLocalWrite::Applied, Some(_)));
    &&& (action is Commit <==> applied)
    &&& (action is Abort <==> write is Ok && !applied)
    &&& (action is AbortError <==> write is Err)
    &&& (action matches DeleteLocalPublication::Commit(history) ==>
        write == Ok((DeleteLocalWrite::Applied, Some(history))))
    &&& (action matches DeleteLocalPublication::AbortError(error) ==> write == Err(error))
}

pub open spec fn agent_delete_claim_attempt_rule<T, E>(
    attempt: DeleteClaimAttempt<T, DeleteClaimError<E>>, action: DeleteClaimRetry<T, E>,
) -> bool {
    match attempt {
        DeleteClaimAttempt::Open(result) | DeleteClaimAttempt::Begin(result) => match result {
            Ok(value) => action matches DeleteClaimRetry::Use(received) && received == value,
            Err(DeleteClaimError::Transient) => action is Retry,
            Err(DeleteClaimError::Terminal(error)) =>
                action matches DeleteClaimRetry::Fail(received) && received == error,
        },
        DeleteClaimAttempt::Stage(result) => match result {
            Ok(None) => action is AbortEmpty,
            Ok(Some(value)) => action matches DeleteClaimRetry::Use(received) && received == value,
            Err(DeleteClaimError::Transient) => action is AbortRetry,
            Err(DeleteClaimError::Terminal(error)) =>
                action matches DeleteClaimRetry::AbortError(received) && received == error,
        },
        DeleteClaimAttempt::Finish(result) => match result {
            None => action is Retry,
            Some(value) => action matches DeleteClaimRetry::Use(received) && received == value,
        },
    }
}

pub open spec fn agent_delete_local_commit_rule<T, C, E>(
    commit: DeleteClaimCommit<T, C, E>, action: DeleteClaimCommitAction<T, C, E>,
) -> bool {
    match commit {
        DeleteClaimCommit::Committed { settled_locally } =>
            (action is NoClaim <==> settled_locally)
            && (action is ReturnClaim <==> !settled_locally),
        DeleteClaimCommit::Retry => action is NoClaim,
        DeleteClaimCommit::Unknown { local, time, error } => match (local, time) {
            (Some(history), Some(at)) =>
                action matches DeleteClaimCommitAction::Readback {
                    local: carried_history, time: carried_time, error: carried_error,
                } && (carried_history, carried_time, carried_error) == (history, at, error),
            _ => action matches DeleteClaimCommitAction::Unavailable(carried) && carried == error,
        },
        DeleteClaimCommit::Readback { exact, error } =>
            exact && action is NoClaim
            || (!exact && (action matches DeleteClaimCommitAction::Unavailable(carried)
                && carried == error)),
        DeleteClaimCommit::Failed(error) =>
            action matches DeleteClaimCommitAction::Unavailable(carried) && carried == error,
    }
}

pub open spec fn delete_paused_label(supplied: Option<&str>, expected: &str) -> bool {
    supplied matches Some(value) && value@ == expected@
}

pub open spec fn agent_delete_paused_evidence_rule(
    observed: DeletePausedEvidence<'_>, action: DeletePausedAction<'_>,
) -> bool {
    match observed {
        DeletePausedEvidence::Fence(value) => match value {
            Some(fence) if fence > 0 =>
                action matches DeletePausedAction::ReadMaterialization(read) && read as int == fence as int,
            _ => action is Conflict,
        },
        DeletePausedEvidence::Materialization { ready, pinned, target } => {
            let ready_matches = delete_paused_label(ready.agent, target.agent)
                && delete_paused_label(ready.worktree_path, target.worktree_path);
            let open_matches = delete_paused_label(pinned.agent, target.agent)
                && delete_paused_label(pinned.workspace, target.workspace)
                && delete_paused_label(pinned.worktree, target.worktree);
            let source = match (ready.key, pinned.key) {
                (Some(key), _) if ready_matches => Some(key),
                (_, Some(key)) if open_matches => Some(key),
                _ => None,
            };
            match source {
                Some(key) => action matches DeletePausedAction::UseKey(selected) && selected@ == key@,
                None => action is ReadJournal,
            }
        },
        DeletePausedEvidence::Journal { no_runtime_effects, markers, arrays, workspace_control } =>
            agent_delete_paused_journal_rule(no_runtime_effects, markers@, arrays@, workspace_control, action),
        DeletePausedEvidence::ManualException(allowed) => {
            (action is WithoutKey <==> allowed) && (action is Conflict <==> !allowed)
        },
    }
}

pub open spec fn agent_delete_paused_journal_rule(
    no_runtime_effects: bool, markers: Seq<bool>, arrays: Seq<Option<usize>>,
    workspace_control: bool, action: DeletePausedAction<'_>,
) -> bool {
    let no_open = no_runtime_effects && agent_delete_empty_journal(markers, arrays);
    &&& (action is WithoutKey <==> no_open)
    &&& (action is CheckManualException <==> !no_open && workspace_control)
    &&& (action is Conflict <==> !no_open && !workspace_control)
}

} // verus!
