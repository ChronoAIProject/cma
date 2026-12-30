verus! {

pub open spec fn create_success_revision_result(
    sandbox: &str,
    target: &str,
    status: SandboxStatus,
    phase: OpExecPhase,
    generation: u64,
    revision: u64,
    result: Option<u64>,
) -> bool {
    match result {
        Some(next) => sandbox@ == target@ && status is Provisioning && phase is Executing
            && generation == 1 && next as int == revision as int + 1,
        None => sandbox@ != target@ || !(status is Provisioning) || !(phase is Executing)
            || generation != 1 || revision == u64::MAX,
    }
}

pub open spec fn create_failure_description_result(
    cause: RollbackCause,
    result: (&str, &str),
) -> bool {
    let (class, detail) = result;
    &&& (cause is Deadline ==> class@ == "sandbox_create_timeout"@
        && detail@ == "Sandbox creation did not complete"@)
    &&& (cause is EffectRefused ==> class@ == "sandbox_create_refused"@
        && detail@ == "Sandbox creation did not complete"@)
    &&& (cause is CreateCredentialExpiry ==> class@ == "terminal_security"@
        && detail@ == "The managed Sandbox credential expires within the safety margin"@)
}

pub open spec fn prepared_create_custody_result(
    runtime: Option<u64>,
    claim: u64,
    warm: Option<u64>,
    result: Option<(u64, u64)>,
) -> bool {
    match result {
        Some((generation, fence)) => runtime == Some(claim) && claim > 0
            && generation == claim
            && (match warm {
                None => fence == 1,
                Some(previous) => previous > 0 && fence as int == previous as int + 1
                    && fence < i64::MAX as u64,
            }),
        None => runtime != Some(claim) || claim == 0
            || (match warm {
                Some(previous) => previous == 0 || previous as int + 1 >= i64::MAX as int,
                None => false,
            }),
    }
}

pub open spec fn prepared_child_fence_result(origin: u64, result: u64) -> bool {
    &&& (origin == 1 ==> result == 1)
    &&& (origin != 1 && origin <= 3 ==> result == 2)
    &&& (origin > 3 ==> result as int + 1 == origin as int)
}

pub open spec fn prepared_claim_epoch_result(
    old: &str, new: &str, epoch: u64, result: Option<u64>,
) -> bool {
    let advance = if old@ == new@ { 0int } else { 1int };
    let next = epoch as int + advance;
    match result {
        Some(selected) => new@.len() > 0 && epoch > 0 && selected as int == next
            && next <= i64::MAX as int,
        None => new@.len() == 0 || epoch == 0 || next > i64::MAX as int,
    }
}

pub open spec fn prepared_rollback_marker_result(
    phase: OpExecPhase, until: i64, deadline: i64, now: i64,
    stored: Option<RollbackCause>, requested: Option<RollbackCause>, result: PreparedMarker,
) -> bool {
    let live = now < until;
    let executing = phase is Executing;
    let cause_due = requested matches Some(cause) && (!(cause is Deadline) || now >= deadline);
    match result {
        PreparedMarker::Superseded => !live || (executing && stored is None && !cause_due),
        PreparedMarker::Corrupt => live && ((executing && stored is Some) || (!executing && stored is None)),
        PreparedMarker::Replay(cause) => live && !executing && stored == Some(cause),
        PreparedMarker::Install(cause) => live && executing && stored is None && cause_due
            && requested == Some(cause),
    }
}


pub open spec fn prepared_terminal_live_result(
    phase: OpExecPhase, requested: OpExecPhase, until: i64, deadline: i64, now: i64, result: bool,
) -> bool {
    let publication = requested is Executing;
    result <==> phase == requested && now < until && (!publication || now < deadline)
}



pub open spec fn prepared_admission_lineage_result(
    reserved: PreparedChildIdentity<'_>, requested: PreparedChildIdentity<'_>, result: bool,
) -> bool {
    result <==> (reserved.lifecycle matches Some(parent) && requested.lifecycle matches Some(agent)
        && parent@ == agent@)
        && reserved.owner@ == requested.owner@
        && reserved.workspace@ == requested.workspace@
        && reserved.worktree@ == requested.worktree@
        && reserved.agent@ == requested.agent@
}

pub open spec fn prepared_stage_inputs_result(
    directory: Option<&str>, ready: bool, claimed_at: &str, requested_at: &str,
    profile_digest: &str, computed_digest: &str, result: bool,
) -> bool {
    result <==> directory is Some && ready && requested_at@ == claimed_at@
        && computed_digest@ == profile_digest@
}

pub open spec fn prepared_command_revision_result(
    command: &str, slot: Option<&str>, status: AgentResponseStatus, revision: u64,
    release_fence: Option<u64>, interrupted: bool, work: PreparedCommandWork, result: Option<u64>,
) -> bool {
    let held = slot matches Some(occupying) && occupying@ == command@
        && status is Queued && release_fence is None && !interrupted;
    let untouched = work.deferred_attempts == 0 && !work.leased && !work.dispatched
        && !work.failed && !work.observed;
    match result {
        Some(next) => held && untouched && next as int == revision as int + 1,
        None => !held || !untouched || revision == u64::MAX,
    }
}


pub open spec fn cleanup_member_at(
    target: (&str, &str, &str), members: Seq<PreparedCleanupMember<'_>>, i: int,
) -> bool {
    let entry = members[i];
    0 <= i < members.len() && entry.name@ == target.0@ && entry.sandbox_uid@ == target.1@
        && (entry.pvc_uid matches Some(value) && value@ == target.2@)
}

pub open spec fn prepared_cleanup_member_result(
    target: (&str, &str, &str), members: &[PreparedCleanupMember<'_>], result: Option<usize>,
) -> bool {
    match result {
        Some(index) => cleanup_member_at(target, members@, index as int)
            && forall|i: int| 0 <= i < index ==> !cleanup_member_at(target, members@, i),
        None => forall|i: int| 0 <= i < members@.len() ==> !cleanup_member_at(target, members@, i),
    }
}


pub open spec fn prepared_forward_readback_result<C, R, H>(
    status: SandboxStatus, terminal: &PreparedTerminal<C, R, H>, result: Option<(&C, &R)>,
) -> bool {
    match terminal {
        PreparedTerminal::Succeeded { credential, resources } => {
            if status is Active { result == Some((credential, resources)) } else { result is None }
        }
        PreparedTerminal::RolledBack { .. } => result is None,
    }
}

pub open spec fn prepared_rollback_readback_result<C, R, H>(
    status: SandboxStatus, terminal: &PreparedTerminal<C, R, H>, cause: RollbackCause, result: bool,
) -> bool {
    result <==> (status is Failed && (terminal matches PreparedTerminal::RolledBack { cause: saved, .. }
        && *saved == cause))
}

}
