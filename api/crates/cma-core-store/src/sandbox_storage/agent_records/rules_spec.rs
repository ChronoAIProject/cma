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

/// A present pair has one comparison answer and it is equality of the two values.
#[verifier::prophetic]
pub open spec fn strict_field_equality<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    equal: F, stored: &'a T, expected: &'a T,
) -> bool {
    &&& equal.requires((stored, expected))
    &&& forall |same: bool| #[trigger] equal.ensures((stored, expected), same)
        ==> same == (*stored == *expected)
}

pub open spec fn agent_state_rule<T>(
    stored_status: Option<&T>, status: &T, stored_pending: Option<bool>, pending: bool,
    stored_generation: Option<&T>, generation: &T, matches: bool,
) -> bool {
    matches <==> stored_pending == Some(pending)
        && (stored_status matches Some(actual) && *actual == *status)
        && (stored_generation matches Some(actual) ==> *actual == *generation)
}

#[verifier::prophetic]
pub open spec fn turn_policy_rule<'a, T, A, V: FnOnce(&'a T) -> bool, F: FnOnce(&'a T, &'a A) -> bool>(
    timeout: &'a T, agent: &'a A, valid: V, same_incarnation: F, result: Result<(), TurnPolicyRefusal>,
) -> bool {
    match result {
        Ok(()) => valid.ensures((timeout,), true) && same_incarnation.ensures((timeout, agent), true),
        Err(TurnPolicyRefusal::OtherIncarnation) => valid.ensures((timeout,), true)
            && same_incarnation.ensures((timeout, agent), false),
        Err(TurnPolicyRefusal::Invalid) => valid.ensures((timeout,), false),
    }
}

pub open spec fn agent_create_rule(
    revision: u64, has_resolved_skills: bool, live_skill_count: usize, last_seq: u64,
    result: Result<(), AgentCreateRefusal>,
) -> bool {
    let pristine = revision == 1 && !has_resolved_skills && live_skill_count == 0;
    match result {
        Ok(()) => pristine && last_seq == 0,
        Err(AgentCreateRefusal::Conflict) => !pristine,
        Err(AgentCreateRefusal::Sequence) => pristine && last_seq != 0,
    }
}

pub open spec fn agent_row_rule(columns: AgentRowColumns, agrees: bool) -> bool {
    agrees <==> {
        &&& columns.texts
        &&& columns.shard
        &&& columns.state
        &&& columns.lease
        &&& columns.numbers
    }
}

/// Both checks can be asked, and each has one answer. The second one is asked only for a valid timeout.
#[verifier::prophetic]
pub open spec fn turn_policy_checks<'a, T, A, V: FnOnce(&'a T) -> bool, F: FnOnce(&'a T, &'a A) -> bool>(
    timeout: &'a T, agent: &'a A, valid: V, same_incarnation: F,
) -> bool {
    &&& valid.requires((timeout,))
    &&& !(valid.ensures((timeout,), true) && valid.ensures((timeout,), false))
    &&& valid.ensures((timeout,), true) ==> same_incarnation.requires((timeout, agent))
        && !(same_incarnation.ensures((timeout, agent), true)
            && same_incarnation.ensures((timeout, agent), false))
}

}

verus! {
pub open spec fn signed_column_rule(column: LeaseColumn<'_>, fence: Option<i64>) -> bool {
    match column {
        LeaseColumn::Signed(number) => fence == Some(number),
        _ => fence is None,
    }
}
}
