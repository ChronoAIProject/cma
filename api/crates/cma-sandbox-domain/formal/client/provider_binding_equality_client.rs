use cma_sandbox_domain::binding::model::binding_initial_stage;
use cma_sandbox_domain::binding::model::{plan_binding_conversation_start, BindingConversationStart};
use cma_sandbox_domain::binding::model::{next_retained_binding_revision, retained_binding_reconfigure_allowed};
use cma_sandbox_domain::binding::endpoint::valid_tool_endpoint;
use cma_sandbox_domain::binding::{model::{retained_binding_fields_allowed, retained_binding_lifecycle_allowed}, validation::valid_tagged_sha256};
use cma_sandbox_domain::binding::model::{
    same_provider_binding, BindingState, BindingWork, ExistingBindingAgent, ProviderBinding,
};
use cma_sandbox_domain::binding::profile::{BindingProfilePlan, SessionAffinity};
use cma_sandbox_domain::profiles::{AgentProfileContent, PermissionLevel, ThinkingEffort};
use cma_types::{resource_access::ResourceOwner, AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use vstd::prelude::*;

verus! {

fn retained_fixture(agent: AgentId) -> (binding: ProviderBinding)
    ensures binding.existing_agent is Some,
        binding.existing_agent->0.agent_id.0@ == agent.0@,
{
    ProviderBinding {
        binding_id: "binding".to_owned(),
        reset_format: None,
        existing_agent: Some(ExistingBindingAgent {
            agent_id: agent, worktree_id: WorktreeId("tree".to_owned()),
        }),
        manager: SubjectId("manager".to_owned()),
        owner: SubjectId("owner".to_owned()),
        profile_digest: "profile".to_owned(),
        sandbox_id: SandboxId("sandbox".to_owned()),
        workspace_id: WorkspaceId("workspace".to_owned()),
        state: BindingState::Ready,
        level: 2,
        honoured: Vec::new(),
        refused: Vec::new(),
        profile: BindingProfilePlan {
            configuration_digest: None,
            queue_lifetime_seconds: None,
            session_affinity: SessionAffinity::Conversation,
            organization_owned: false,
            owner: SubjectId("owner".to_owned()),
            name: "profile".to_owned(),
            profile_digest: "profile".to_owned(),
            environment: None,
            agent: AgentProfileContent {
                isolated_agent: false,
                model: None,
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: "prompt".to_owned(),
            },
            honoured: Vec::new(),
            refused: Vec::new(),
        },
        key_sha256: "key".to_owned(),
        tool_endpoint: None,
        generation: 3,
        generation_guard: None,
        work: BindingWork::Idle,
        previous: None,
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        updated_at: "2026-01-01T00:00:00Z".to_owned(),
        revision: 4,
    }
}

pub fn check_provider_binding_equality(left: &ProviderBinding, right: &ProviderBinding) {
    let equal = same_provider_binding(left, right);
    assert(equal ==> match (&left.existing_agent, &right.existing_agent) { (None, None) => true, (Some(a), Some(b)) => a.agent_id.0@ == b.agent_id.0@ && a.worktree_id.0@ == b.worktree_id.0@, _ => false }); // checks provider_binding_equality_rule with provider_binding_equality_client::check_provider_binding_equality in binding_provider_equality::provider_binding_keeps_every_original_identity
    assert(equal ==> left.manager.0@ == right.manager.0@ && left.owner.0@ == right.owner.0@);
    assert(equal ==> (left.generation_guard is None) == (right.generation_guard is None));
    assert(equal ==> (left.previous is None) == (right.previous is None));
    assert(equal ==> left.profile.agent.system_prompt@ == right.profile.agent.system_prompt@);

    let original = retained_fixture(AgentId("first".to_owned()));
    let replacement = retained_fixture(AgentId("other".to_owned()));
    proof {
        reveal_strlit("first");
        reveal_strlit("other");
    }
    let replay = same_provider_binding(&original, &original);
    let changed = same_provider_binding(&original, &replacement);
    assert(replay && !changed);
}

pub fn check_tagged_binding_digest(bytes: &[u8]) {
    let valid = valid_tagged_sha256(bytes);
    let ghost prefix = seq![b's', b'h', b'a', b'2', b'5', b'6', b':'];
    assert(valid ==> prefix.is_prefix_of(bytes@)); // checks tagged_binding_digest_rule with provider_binding_equality_client::check_tagged_binding_digest in binding_provider_equality::provider_binding_validates_tagged_digests_and_original_lifecycle
    assert(valid ==> bytes.len() == 71);
}

pub fn check_retained_binding_lifecycle(binding: &ProviderBinding, times: Option<(u64, u64)>) {
    let valid = retained_binding_lifecycle_allowed(binding, times);
    assert(valid ==> binding.revision > 0); // checks retained_binding_lifecycle_rule with provider_binding_equality_client::check_retained_binding_lifecycle in binding_provider_equality::provider_binding_validates_tagged_digests_and_original_lifecycle
    assert(valid && binding.state is Ready ==> binding.work is Idle && binding.previous is None);
}

pub fn check_retained_binding_owner(binding: &ProviderBinding) {
    let owner = binding.resource_owner();
    assert((owner is Organization) == binding.profile.organization_owned); // checks retained_binding_owner_rule with provider_binding_equality_client::check_retained_binding_owner in binding_provider_equality::profile_transfer_requires_exact_typed_owners
    assert(match owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject.0@ == binding.owner.0@,
    });
}

pub fn check_tool_endpoint(endpoint: &str)
    requires
        vstd::utf8::encode_utf8(endpoint@).len() == 4096,
        forall|i: int| 0 <= i < endpoint@.len() ==>
            ! (#[trigger] endpoint@[i]).is_whitespace() && (endpoint@[i] as u32) >= 32
                && ((endpoint@[i] as u32) < 127 || (endpoint@[i] as u32) > 159),
{
    let at_limit = valid_tool_endpoint(endpoint);
    let missing = valid_tool_endpoint("");
    proof { reveal_strlit(""); }
    assert(at_limit && !missing); // checks tool_endpoint_rule with provider_binding_equality_client::check_tool_endpoint in binding_provider_equality::launch_credential_endpoint_has_a_byte_limit
}

pub fn check_retained_binding_fields(binding: &ProviderBinding) {
    let valid = retained_binding_fields_allowed(binding);
    assert(valid ==> binding.workspace_id.0@.len() > 0); // checks retained_binding_fields_rule with provider_binding_equality_client::check_retained_binding_fields in binding_provider_equality::provider_binding_validates_original_profile_and_hierarchy
    assert(valid ==> binding.profile.owner.0@ == binding.owner.0@
        && binding.profile.profile_digest@ == binding.profile_digest@);
}

pub fn check_retained_binding_reconfigure(binding: &ProviderBinding, profile: &BindingProfilePlan, key: &str) {
    let valid = retained_binding_reconfigure_allowed(binding, profile, key);
    assert(valid ==> binding.key_sha256@ == key@); // checks retained_binding_reconfigure_rule with provider_binding_equality_client::check_retained_binding_reconfigure in binding_provider_equality::borrowed_binding_reconfigure_preserves_runtime_and_revision_order
    assert(valid ==> binding.state is Ready && binding.work is Idle && binding.previous is None);
}

pub fn check_retained_binding_revision(current: u64) {
    let next = next_retained_binding_revision(current);
    assert(match next { Some(revision) => revision as int == current as int + 1, None => current == u64::MAX }); // checks retained_binding_revision_rule with provider_binding_equality_client::check_retained_binding_revision in binding_provider_equality::borrowed_binding_reconfigure_preserves_runtime_and_revision_order
}

pub fn check_binding_conversation_start(binding: &ProviderBinding) {
    let plan = plan_binding_conversation_start(binding);
    assert((plan is Some) == (binding.state is Ready)); // checks binding_conversation_start_rule with provider_binding_equality_client::check_binding_conversation_start in binding_provider_equality::binding_conversation_starts_only_from_ready_with_original_custody
    assert(match plan {
        Some(BindingConversationStart::Provision) => binding.existing_agent is None,
        Some(BindingConversationStart::Borrowed(agent)) => binding.existing_agent is Some
            && agent.agent_id.0@ == binding.existing_agent->0.agent_id.0@
            && agent.worktree_id.0@ == binding.existing_agent->0.worktree_id.0@,
        None => true,
    });
}

pub fn check_binding_initial_stage(profile: &BindingProfilePlan) {
    let (state, work) = binding_initial_stage(profile);
    assert((state is Provisioning) == (profile.environment is Some)); // checks binding_initial_stage_rule with provider_binding_equality_client::check_binding_initial_stage in binding_provider_equality::binding_construction_preserves_initial_stage_and_custody
    assert((work is AwaitingCredential) == (profile.environment is Some));
    assert(profile.environment is None ==> state is Failed && work is Idle);
}

}
