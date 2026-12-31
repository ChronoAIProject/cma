use vstd::prelude::proof;

verus! {

pub open spec fn binding_page_limit_rule(limit: u16, result: Result<i64, &'static str>) -> bool {
    let positive_bounded = 1 <= limit <= 200;
    match result {
        Ok(page) => positive_bounded && page as int == limit as int,
        Err(reason) => !positive_bounded && reason@ == "binding page limit must be between 1 and 200"@,
    }
}

pub open spec fn tool_agent_identity_field_text(
    fields: (Option<&str>, Option<&str>),
) -> Option<Seq<char>> {
    match (super::audit::field_text(fields.0), super::audit::field_text(fields.1)) {
        (Some(indexed), Some(retained)) if indexed == retained && indexed.len() > 0 => Some(indexed),
        _ => None,
    }
}

pub open spec fn tool_agent_identity_field_rule(
    fields: (Option<&str>, Option<&str>), result: Option<&str>,
) -> bool {
    super::audit::field_text(result) == tool_agent_identity_field_text(fields)
}

pub open spec fn tool_agent_identity_rule(
    requested: &str, observed: ToolAgentIdentityFields, result: Option<ToolAgentIdentity>,
) -> bool {
    let agent = super::audit::field_text(observed.agent_id);
    let owner = tool_agent_identity_field_text(observed.owner);
    let sandbox = tool_agent_identity_field_text(observed.sandbox_id);
    let creation = tool_agent_identity_field_text(observed.creation_key);
    match result {
        Some(identity) => agent == Some(requested@) && identity.agent_id@ == requested@
            && owner == Some(identity.owner@) && sandbox == Some(identity.sandbox_id@)
            && creation == Some(identity.creation_key@),
        None => agent != Some(requested@) || owner is None || sandbox is None || creation is None,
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
    expected: Option<u64>, previous: Option<&str>, next: &str, plan: BindingSavePlan,
) -> bool {
    match (expected, plan) {
        (None, BindingSavePlan::Insert(key)) => key@ == next@,
        (Some(expected), BindingSavePlan::Update { revision, previous_key, next_key }) =>
            revision as int == expected as int
                && (match previous { Some(prior) => previous_key@ == prior@, None => false })
                && next_key@ == next@,
        (Some(expected), BindingSavePlan::Conflict) =>
            expected <= i64::MAX as u64 && previous is None,
        (Some(expected), BindingSavePlan::RevisionOutOfRange) => expected > i64::MAX as u64,
        _ => false,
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

pub open spec fn recovery_runtime_snapshot(value: Option<RecoveryRuntime>)
    -> Option<(Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)>
{
    match value {
        None => None,
        Some(runtime) => Some((super::audit::field_text(runtime.boot_id), runtime.id@,
            runtime.version@, runtime.provision_generation, runtime.bound_at@)),
    }
}

pub open spec fn recovery_credential_snapshot(value: Option<RecoveryCredential>)
    -> Option<(u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>)>
{
    match value {
        None => None,
        Some(credential) => Some((credential.generation, credential.key_id@, credential.state_version,
            credential.issued_at@, credential.expires_at@, credential.grant_fingerprint@)),
    }
}

pub open spec fn recovery_runtime_match_rule(
    prior: Option<RecoveryRuntime>, observed: Option<RecoveryRuntime>, same: bool,
) -> bool {
    same == (recovery_runtime_snapshot(prior) == recovery_runtime_snapshot(observed))
}

pub open spec fn recovery_credential_match_rule(
    prior: Option<RecoveryCredential>, observed: Option<RecoveryCredential>, same: bool,
) -> bool {
    same == (recovery_credential_snapshot(prior) == recovery_credential_snapshot(observed))
}

pub open spec fn sandbox_recovery_plan_rule(
    prior: Option<SandboxRecoveryAuthority>, observed: SandboxRecoveryAuthority, plan: RecoveryPlan,
) -> bool {
    match prior {
        None => plan is Capture,
        Some(prior) => {
            let previous = (recovery_runtime_snapshot(prior.runtime), prior.generation_high_water,
                recovery_credential_snapshot(prior.credential));
            let incoming = (recovery_runtime_snapshot(observed.runtime), observed.generation_high_water,
                recovery_credential_snapshot(observed.credential));
            if previous == incoming { plan is Keep } else { plan is Refuse }
        },
    }
}

pub open spec fn recovery_agent_profile_identity(profile: RecoveryAgentProfile) -> (Seq<char>, u32) {
    (profile.id@, profile.revision)
}

pub open spec fn recovery_agent_profiles_rule(
    prior: Seq<RecoveryAgentProfile>, observed: Seq<RecoveryAgentProfile>,
) -> bool {
    prior.len() == observed.len()
        && forall |i: int| 0 <= i < observed.len() ==>
            recovery_agent_profile_identity(prior[i]) == recovery_agent_profile_identity(observed[i])
}

pub open spec fn workspace_recovery_plan_rule(
    prior: Option<WorkspaceRecoveryAuthority>, observed: WorkspaceRecoveryAuthority, plan: RecoveryPlan,
) -> bool {
    match prior {
        None => plan is Capture,
        Some(prior) => {
            let recorded = (prior.origin_index, prior.profile_id@, prior.profile_revision,
                prior.profile_digest@, prior.profile_name@, prior.path@);
            let incoming = (observed.origin_index, observed.profile_id@, observed.profile_revision,
                observed.profile_digest@, observed.profile_name@, observed.path@);
            let same = recorded == incoming
                && super::audit::audit_replay_fields(prior.origin@, observed.origin@, true)
                && super::audit::audit_replay_fields(prior.profile_location@, observed.profile_location@, true)
                && super::audit::audit_replay_fields(prior.setup_commands@, observed.setup_commands@, true)
                && recovery_agent_profiles_rule(prior.agent_profiles@, observed.agent_profiles@)
                && super::audit::audit_replay_fields(prior.source@, observed.source@, true)
                && super::audit::same_audit_field(prior.resolved_commit, observed.resolved_commit);
            if same { plan is Keep } else { plan is Refuse }
        },
    }
}

pub open spec fn binding_keep_alive_rule(
    binding_sandbox: &str, sandbox: &str, binding_owner: &str, owner: &str,
    setting: Option<bool>, result: BindingKeepAlive,
) -> bool {
    let same_parent = (binding_sandbox@, binding_owner@) == (sandbox@, owner@);
    match result {
        BindingKeepAlive::Keep => same_parent && setting == Some(true),
        BindingKeepAlive::Fence => same_parent && setting != Some(true),
        BindingKeepAlive::Conflict => !same_parent,
    }
}

pub open spec fn binding_reset_input_rule<B, E>(
    continuation: bool, binding: Option<B>, event: Option<E>, result: Option<(B, E)>,
) -> bool {
    match result {
        Some((proof, input)) => !continuation && binding == Some(proof) && event == Some(input),
        None => continuation || binding is None || event is None,
    }
}

pub open spec fn binding_authority_start_rule(authority: Seq<u8>, result: Option<usize>) -> bool {
    let prefix = seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    match result {
        Some(offset) => offset == 8 && super::provider_keys::key_prefix_at(authority, 0, prefix),
        None => !super::provider_keys::key_prefix_at(authority, 0, prefix),
    }
}

pub open spec fn managed_tool_conversation_rule(
    creation_key: Seq<u8>, sandbox_endpoint: bool, binding_endpoint: bool, result: bool,
) -> bool {
    let managed = super::provider_keys::key_prefix_at(creation_key, 0,
        seq![b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':']);
    result == (managed && (sandbox_endpoint || binding_endpoint))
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

pub open spec fn parent_fence_rule(
    id: &str, revision: u64, schema: i64, result: Result<ParentFence, &str>,
) -> bool {
    match result {
        Ok(fence) => fence.id@ == id@ && fence.expected_revision as int == revision as int
            && fence.schema_version == schema && fence.advance == 1,
        Err(reason) => revision > i64::MAX as u64
            && reason@ == "binding version exceeds the BSON integer range"@,
    }
}

pub open spec fn conversation_address_rule(
    binding: &str, generation: u64, conversation: &str, result: (&str, u64, &str),
) -> bool {
    (result.0@, result.1, result.2@) == (binding@, generation, conversation@)
}

pub open spec fn conversation_agent_filter_rule(
    verified: bool, binding: &str, generation: u64, agent: &str,
    result: Result<(&str, i64, &str), ConversationFilterError>,
) -> bool {
    match result {
        Ok((parent, signed, selected)) => verified && parent@ == binding@ && selected@ == agent@
            && signed as int == generation as int,
        Err(ConversationFilterError::Index(reason)) => !verified
            && reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
        Err(ConversationFilterError::Generation) => verified && generation > i64::MAX as u64,
        Err(ConversationFilterError::Limit(_)) => false,
    }
}

pub open spec fn conversation_page_filter_rule(
    binding: &str, generation: u64, after: Option<&str>, limit: u16,
    result: Result<ConversationPage, ConversationFilterError>,
) -> bool {
    match result {
        Ok(page) => 1 <= limit <= 200 && page.limit == limit as i64 && page.binding@ == binding@
            && page.generation as int == generation as int
            && super::audit::field_text(page.after) == super::audit::field_text(after),
        Err(ConversationFilterError::Limit(reason)) => (limit == 0 || limit > 200)
            && reason@ == "binding page limit must be between 1 and 200"@,
        Err(ConversationFilterError::Generation) => 1 <= limit <= 200 && generation > i64::MAX as u64,
        Err(ConversationFilterError::Index(_)) => false,
    }
}

pub open spec fn association_scope_rule(
    owner: &str, agent: &str, access: AssociationAccess, result: AssociationScope,
) -> bool {
    result.owner@ == owner@ && result.agent@ == agent@
        && ((access is Tool) <==> result.exclude_borrowed)
        && match result.after {
            None => (access is Tool) || (access matches AssociationAccess::Page(after) && after is None),
            Some(cursor) => access matches AssociationAccess::Page(Some(after)) && cursor@ == after@,
        }
}

pub open spec fn tool_generation_scope_rule(
    binding: &str, generation: u64, agent: &str, result: Option<(&str, i64, &str)>,
) -> bool {
    match result {
        None => generation > i64::MAX as u64,
        Some((parent, bson, selected)) => parent@ == binding@ && bson as int == generation as int
            && selected@ == agent@,
    }
}

pub open spec fn association_scan_limit_rule(limit: u16, result: u32) -> bool {
    result as int - limit as int == 1
}

pub open spec fn association_parent_rule<T>(parent: Option<T>, result: Result<T, &str>) -> bool {
    match result {
        Ok(binding) => parent == Some(binding),
        Err(reason) => parent is None && reason@ == "provider association parent is missing"@,
    }
}

pub open spec fn conversation_authority_read_rule<Authority>(
    submitted: Option<ConversationAuthorityInput<Authority>>,
    verified: bool,
    plan: Result<Option<ConversationAuthorityRead<Authority>>, &str>,
) -> bool {
    match submitted {
        None => plan == Ok(None),
        Some(_) if !verified => match plan {
            Err(reason) => reason@ == "binding uniqueness is unverified; prepare schema and restart"@,
            _ => false,
        },
        Some(input) => match plan {
            Ok(Some(plan)) => plan.authority == input.authority
                && plan.parent.0@ == "_id"@ && plan.parent.1@ == input.parent.0@
                && plan.parent.2 == input.parent.1 && plan.child.0@ == "_id"@
                && plan.child.1@ == input.child.0@ && plan.child.2 == input.child.1
                && plan.child.3@ == input.child.2@,
            _ => false,
        },
    }
}

pub open spec fn conversation_authority_row_rule<T, E>(
    observed: Option<T>, missing: E, result: Result<T, E>,
) -> bool {
    match observed {
        Some(row) => result == Ok(row),
        None => result == Err(missing),
    }
}

}
