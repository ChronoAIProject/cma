verus! {

pub open spec fn skill_member_rule(asks: ClaimMember<'_>, protocol: u32, unclaimed: &str, result: bool) -> bool {
    result == {
        &&& asks.protocol == protocol
        &&& !asks.blank
        &&& asks.member@ != unclaimed@
        &&& (asks.local matches Some(local) ==> local@ == asks.member@)
    }
}

pub open spec fn skill_due_read_rule(limit: u16, greatest: u16, accepted: bool, buckets: usize, result: DueRead) -> bool {
    match result {
        DueRead::InvalidPage => !(1 <= limit <= greatest),
        DueRead::Nothing => 1 <= limit <= greatest && !(accepted && buckets > 0),
        DueRead::Rows => 1 <= limit <= greatest && accepted && buckets > 0,
    }
}

pub open spec fn skill_lease_read_rule(fields: usize, result: bool) -> bool {
    result == (fields > 1)
}

pub open spec fn skill_stored_shard(stored: StoredShard) -> Option<int> {
    match stored {
        StoredShard::Int32(number) => Some(number as int),
        StoredShard::Int64(number) => Some(number as int),
        StoredShard::Other => None,
    }
}

pub open spec fn skill_due_row_rule(row: DueRow<'_>, result: bool) -> bool {
    result == {
        &&& row.agent@.len() > 0
        &&& row.sandbox@.len() > 0
        &&& row.served
        &&& skill_stored_shard(row.stored_shard) == Some(row.shard as int)
        &&& row.lease != Some(false)
    }
}

pub open spec fn skill_page_full_rule(found: usize, limit: u16, result: bool) -> bool {
    result == (found == limit)
}

pub open spec fn skill_claim_starts_rule(accepted: bool, in_scope: bool, lease_seconds: u64, result: bool) -> bool {
    result == (accepted && in_scope && lease_seconds >= 1)
}

pub open spec fn skill_authority_rule(held: HeldAuthority<'_>, member: &str, protocol: u32, agent: &str, sandbox: &str, result: bool) -> bool {
    result == {
        &&& held.current
        &&& held.member@ == member@
        &&& held.protocol == protocol
        &&& held.agent@ == agent@
        &&& (held.placed matches Some(placed) && placed.0@ == agent@ && placed.1@ == sandbox@)
    }
}

pub open spec fn skill_owner_rule(owned: bool, epoch: Option<u64>, result: ClaimOwner) -> bool {
    match result {
        ClaimOwner::Unowned => !owned,
        ClaimOwner::Refused => owned && epoch is None,
        ClaimOwner::Epoch(kept) => owned && epoch == Some(kept),
    }
}

pub open spec fn skill_still_due_rule(read: (&str, &str), candidate: (&str, &str), leased: bool, due: bool, result: bool) -> bool {
    result == (read.0@ == candidate.0@ && read.1@ == candidate.1@ && !leased && due)
}

pub open spec fn skill_claim_expiry_rule(server_ms: i64, lease_ms: u128, result: Option<i64>) -> bool {
    let end = server_ms + lease_ms;
    if lease_ms <= i64::MAX && end <= i64::MAX {
        result matches Some(stored) && stored == end
    } else {
        result is None
    }
}

#[verifier::prophetic]
pub open spec fn skill_driver_error_rule<D, E, F: Fn(&E) -> bool>(error: E, transient: F, leave: ClaimLeave<D, E>) -> bool {
    match leave {
        ClaimLeave::Again => transient.ensures((&error,), true),
        ClaimLeave::Failed(kept) => transient.ensures((&error,), false) && kept == error,
        _ => false,
    }
}

#[verifier::prophetic]
pub open spec fn skill_step_known<A, D, E, G: Fn(&D) -> bool, F: Fn(&E) -> bool>(
    outcome: Result<Option<A>, FenceFailure<D, E>>, conflict: G, transient: F,
) -> bool {
    match outcome {
        Ok(_) => true,
        Err(FenceFailure::Domain(refusal)) => conflict.requires((&refusal,)),
        Err(FenceFailure::Driver(error)) => transient.requires((&error,)),
    }
}

#[verifier::prophetic]
pub open spec fn skill_claim_step_rule<A, D, E, G: Fn(&D) -> bool, F: Fn(&E) -> bool>(
    outcome: Result<Option<A>, FenceFailure<D, E>>, conflict: G, transient: F, step: Result<A, ClaimLeave<D, E>>,
) -> bool {
    match outcome {
        Ok(Some(claimed)) => step == Ok::<A, ClaimLeave<D, E>>(claimed),
        Ok(None) => step == Err::<A, ClaimLeave<D, E>>(ClaimLeave::Unclaimed),
        Err(FenceFailure::Domain(refusal)) => {
            ||| step == Err::<A, ClaimLeave<D, E>>(ClaimLeave::Unclaimed) && conflict.ensures((&refusal,), true)
            ||| step == Err::<A, ClaimLeave<D, E>>(ClaimLeave::Refused(refusal)) && conflict.ensures((&refusal,), false)
        },
        Err(FenceFailure::Driver(error)) => step matches Err(leave) && skill_driver_error_rule(error, transient, leave),
    }
}

pub open spec fn skill_claim_end_rule<A, E>(claimed: A, reply: ClaimReply<E>, end: ClaimEnd<A, E>) -> bool {
    end == match reply {
        ClaimReply::Committed => ClaimEnd::<A, E>::Claimed(claimed),
        ClaimReply::Retry => ClaimEnd::<A, E>::Again,
        ClaimReply::Failed(error) => ClaimEnd::<A, E>::Failed(error),
        ClaimReply::Unknown(error) => ClaimEnd::<A, E>::Failed(error),
    }
}

pub open spec fn skill_claim_reply_rule<E>(resolution: CommitResolution<E>, reply: ClaimReply<E>) -> bool {
    match resolution {
        CommitResolution::Committed => reply is Committed,
        CommitResolution::Retry(_) => reply is Retry,
        CommitResolution::Failed(error) => reply == ClaimReply::<E>::Failed(error),
        CommitResolution::Unknown(error) => reply == ClaimReply::<E>::Unknown(error),
    }
}

pub open spec fn skill_claim_fence_rule(fence: u64, known: Option<u64>) -> bool {
    known == if fence == 0 { None::<u64> } else { Some(fence) }
}

#[verifier::prophetic]
pub open spec fn skill_attempt_left_rule<A, D, E, F: FnOnce(E) -> D>(
    leave: ClaimLeave<D, E>, convert: F, answer: Result<Option<Option<A>>, D>,
) -> bool {
    match leave {
        ClaimLeave::Again => answer == Ok::<Option<Option<A>>, D>(None),
        ClaimLeave::Unclaimed => answer == Ok::<Option<Option<A>>, D>(Some(None)),
        ClaimLeave::Refused(refusal) => answer == Err::<Option<Option<A>>, D>(refusal),
        ClaimLeave::Failed(error) => answer matches Err(refusal) && convert.ensures((error,), refusal),
    }
}

#[verifier::prophetic]
pub open spec fn skill_attempt_ended_rule<A, D, E, F: FnOnce(E) -> D>(
    end: ClaimEnd<A, E>, convert: F, answer: Result<Option<Option<A>>, D>,
) -> bool {
    match end {
        ClaimEnd::Claimed(claimed) => answer == Ok::<Option<Option<A>>, D>(Some(Some(claimed))),
        ClaimEnd::Again => answer == Ok::<Option<Option<A>>, D>(None),
        ClaimEnd::Failed(error) => answer matches Err(refusal) && convert.ensures((error,), refusal),
    }
}

pub open spec fn skill_parent_guard_rule(sandbox: &str, owner: &str, guard: &SkillParentGuard<'_>) -> bool {
    &&& guard.sandbox@ == sandbox@
    &&& guard.owner@ == owner@
    &&& guard.status@ == "active"@
    &&& guard.absent@[0]@ == "retirement_seal"@
    &&& guard.absent@[1]@ == "native_retirement_action_v1"@
    &&& guard.empty_capture@ == "record.lifecycle.checkpoint_capture"@
}

pub open spec fn skill_due_guard_rule(now: &str, guard: &SkillDueGuard<'_>) -> bool {
    &&& guard.submit_at@ == now@
    &&& guard.ready_source@ == "$work_ready_at"@
    &&& guard.lease_source@ == "$work_lease_expires_at"@
    &&& guard.agent_status@ == "ready"@
    &&& guard.skill_source@ == "$record.work.live_skills"@
    &&& guard.skill_index == -1
    &&& guard.skill_status@ == "pending"@
    &&& guard.absent@[0]@ == "owned_workspace_cleanup_admission_v1"@
    &&& guard.absent@[1]@ == "channel_reuse_cleanup_execution"@
}

} // verus!
