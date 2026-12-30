verus! {

pub open spec fn binding_page_limit_rule(limit: u16, result: Result<i64, &'static str>) -> bool {
    let positive_bounded = 1 <= limit <= 200;
    match result {
        Ok(page) => positive_bounded && page as int == limit as int,
        Err(reason) => !positive_bounded && reason@ == "binding page limit must be between 1 and 200"@,
    }
}

pub open spec fn binding_fence_match_rule(matched: u64, result: bool) -> bool {
    !result == (matched == 0 || matched > 1)
}

pub open spec fn preparation_authority_rule(
    observed: PreparationAuthority, intent: PreparationAuthority, matches: bool,
) -> bool {
    matches == ((observed.owner@, observed.manager@, observed.generation, observed.revision)
        == (intent.owner@, intent.manager@, intent.generation, intent.revision))
}

pub open spec fn preparation_parent_fence_rule(
    id: &str, revision: u64, fence: PreparationParentFence,
) -> bool {
    (fence.id@, fence.revision, fence.increment) == (id@, revision, 1i64)
        && !fence.channel_reuse_cleanup_exists && !fence.workspace_cleanup_admission_exists
}

pub open spec fn conversation_fresh_admission_rule(
    expected: Option<u64>, found: bool, state: ConversationAdmissionState, required: bool,
) -> bool {
    let skips_admission = (expected is Some) || found
        || state is Failed || state is Retiring || state is Retired;
    !required == skips_admission
}

pub open spec fn conversation_write_revision_rule(
    expected: Option<u64>, write: ConversationWrite,
) -> bool {
    match write {
        ConversationWrite::Insert => expected is None,
        ConversationWrite::Replace(revision) => expected == Some(revision),
    }
}

pub open spec fn binding_save_plan_rule(
    expected: Option<i64>, previous: Option<&str>, next: &str, plan: BindingSavePlan,
) -> bool {
    match plan {
        BindingSavePlan::Insert(key) => expected is None && key@ == next@,
        BindingSavePlan::Update { revision, previous_key, next_key } =>
            expected == Some(revision)
                && (match previous { Some(prior) => previous_key@ == prior@, None => false })
                && next_key@ == next@,
        BindingSavePlan::Conflict => expected is Some && previous is None,
    }
}

pub open spec fn pending_binding_page_rule(
    records: PendingBindingRecords,
    after: Option<&str>,
    limit: u16,
    result: Result<(PendingBindingFilter, Option<&str>, i64), &'static str>,
) -> bool {
    match result {
        Ok((filter, cursor, count)) => 1 <= limit <= 200
            && ((filter is PendingOrRecoverable) == (records is Bindings))
            && cursor == after && count as int == limit as int,
        Err(reason) => (limit == 0 || limit > 200)
            && reason@ == "binding page limit must be between 1 and 200"@,
    }
}

pub open spec fn retain_recovery_authority_rule<T>(prior: Option<T>, observed: T, matches_prior: bool, retained: Option<T>, result: Result<(), &'static str>) -> bool {
    (retained == if prior is None { Some(observed) } else { prior })
        && match result {
            Ok(()) => prior is None || matches_prior,
            Err(reason) => prior is Some && !matches_prior && reason@ == "binding recovery authority changed or is busy"@,
        }
}

pub closed spec fn binding_safety_flags(state: BindingSafety) -> (bool, bool, bool) {
    (state.keys, state.associations, state.preparations)
}

pub open spec fn binding_key_index_rule(state: BindingSafety, result: Result<(), &'static str>) -> bool {
    super::binding_key_rules::unique_index_rule(binding_safety_flags(state).0, result)
}

pub open spec fn binding_association_index_rule(state: BindingSafety, result: Result<(), &'static str>) -> bool {
    super::binding_key_rules::unique_index_rule(binding_safety_flags(state).1, result)
}

pub open spec fn binding_preparation_index_rule(state: BindingSafety, result: Result<(), &'static str>) -> bool {
    super::binding_key_rules::unique_index_rule(binding_safety_flags(state).2, result)
}

pub open spec fn binding_index_observation_rule(previous: (bool, bool, bool), name: Option<&str>, result: (bool, bool, bool)) -> bool {
    let observed = match name {
        Some(value) => Some(value@),
        None => None,
    };
    (!result.0 == (!previous.0 && observed != Some("record.key_sha256_1"@)))
        && (!result.1 == (!previous.1 && observed != Some("binding_generation_agent"@)))
        && (!result.2 == (!previous.2 && observed != Some("binding_id_1_generation_1"@)))
}

}
