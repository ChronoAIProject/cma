verus! {

pub open spec fn stored_text(stored: Option<&str>, value: &str) -> bool {
    stored is Some && stored->0@ == value@
}

pub open spec fn agent_texts_rule(
    stored: AgentTexts<Option<&str>>, value: AgentTexts<&str>, matches: bool,
) -> bool {
    matches == {
        &&& stored_text(stored.id, value.id)
        &&& stored_text(stored.owner, value.owner)
        &&& stored_text(stored.sandbox, value.sandbox)
        &&& stored_text(stored.workspace, value.workspace)
        &&& stored_text(stored.worktree, value.worktree)
        &&& stored_text(stored.creation_key, value.creation_key)
        &&& stored_text(stored.creation_fingerprint, value.creation_fingerprint)
        &&& stored_text(stored.updated_at, value.updated_at)
        &&& stored_text(stored.work_ready_at, value.work_ready_at)
    }
}

pub open spec fn agent_numbers_rule(
    stored: AgentNumbers<Option<i64>>, value: AgentNumbers<i64>, matches: bool,
) -> bool {
    matches == {
        &&& stored.next_fence == Some(value.next_fence)
        &&& stored.revision == Some(value.revision)
        &&& stored.last_seq == Some(value.last_seq)
    }
}

pub open spec fn column_text(column: LeaseColumn<'_>, value: &str) -> bool {
    column matches LeaseColumn::Text(text) && text@ == value@
}

pub open spec fn agent_lease_rule(
    stored: StoredLease<'_>, held: Option<HeldLease<'_>>, matches: bool,
) -> bool {
    matches == match held {
        Some(held) => {
            &&& column_text(stored.holder, held.holder)
            &&& stored.fence == LeaseColumn::Signed(held.fence)
            &&& column_text(stored.expires_at, held.expires_at)
        },
        None => stored.holder is Null && stored.fence is Null && stored.expires_at is Null,
    }
}

pub open spec fn stored_shard_rule(stored: StoredShard, bucket: u16, matches: bool) -> bool {
    matches == match stored {
        StoredShard::Missing => true,
        StoredShard::Narrow(shard) => shard as int == bucket as int,
        StoredShard::Wide(shard) => shard as int == bucket as int,
        StoredShard::Other => false,
    }
}

pub open spec fn agent_state_rule(
    status_equal: bool, pending: bool, stored_pending: Option<bool>, generation_equal: Option<bool>, matches: bool,
) -> bool {
    matches == (status_equal && stored_pending == Some(pending)
        && (generation_equal is None || generation_equal == Some(true)))
}

#[verifier::prophetic]
pub open spec fn turn_policy_rule<F: FnOnce() -> bool>(
    valid: bool, same_incarnation: F, result: Result<(), TurnPolicyRefusal>,
) -> bool {
    match result {
        Ok(()) => valid && same_incarnation.ensures((), true),
        Err(TurnPolicyRefusal::OtherIncarnation) => valid && same_incarnation.ensures((), false),
        Err(TurnPolicyRefusal::Invalid) => !valid,
    }
}

pub open spec fn agent_create_rule(
    revision: u64, has_skills: bool, last_seq: u64, result: Result<(), AgentCreateRefusal>,
) -> bool {
    match result {
        Ok(()) => revision == 1 && !has_skills && last_seq == 0,
        Err(AgentCreateRefusal::Conflict) => revision != 1 || has_skills,
        Err(AgentCreateRefusal::Sequence) => revision == 1 && !has_skills && last_seq != 0,
    }
}

}
