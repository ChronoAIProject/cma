use cma_sandbox_domain::provenance_records::{
    same_agent_creation_provenance, same_creation_origin, same_optional_actor,
    same_provisioning_origin, AgentCreationOrigin, AgentCreationProvenance, AgentOrigin,
};
use cma_types::{
    resource_access::{ResourceActor, ResourceOwner},
    AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use vstd::prelude::*;

verus! {

pub fn check_creation_category(origin: &AgentCreationOrigin) {
    let category = origin.category();
    let unknown = AgentCreationOrigin::LegacyUnknown.category();
    assert((origin is Manual) == (category is Manual) && (origin is Trigger) == (category is Trigger) && (origin is ChannelBridge) == (category is ChannelBridge) && (origin is LegacyUnknown) == (category is LegacyUnknown) && unknown is LegacyUnknown); // checks creation_category_rule with provenance_comparison_client::check_creation_category in provenance_comparison::creation_category_tracks_each_origin
}

pub fn check_exact_provenance_actor(left: Option<&ResourceActor>, right: Option<&ResourceActor>) {
    let actual = same_optional_actor(left, right);
    let human = ResourceActor::Human { subject: SubjectId("owner".to_owned()) };
    let api = ResourceActor::Api { subject: SubjectId("owner".to_owned()), delegation_id: None };
    let same = same_optional_actor(Some(&human), Some(&human));
    let changed = same_optional_actor(Some(&human), Some(&api));
    let missing = same_optional_actor(None, Some(&human));
    assert((actual ==> (left is None) == (right is None)) // checks exact_provenance_actor_rule with provenance_comparison_client::check_exact_provenance_actor in provenance_comparison::provenance_matches_every_retained_field_and_variant
        && same && !changed && !missing);
}

pub fn check_exact_creation_origin(left: &AgentCreationOrigin, right: &AgentCreationOrigin) {
    let actual = same_creation_origin(left, right);
    let original = AgentCreationOrigin::ChannelBridge {
        bridge_id: "bridge".to_owned(), partition_id: "partition".to_owned(),
        generation: 2, source_reference: "source".to_owned(),
    };
    let replacement = AgentCreationOrigin::ChannelBridge {
        bridge_id: "bridge".to_owned(), partition_id: "partition".to_owned(),
        generation: 3, source_reference: "source".to_owned(),
    };
    let same = same_creation_origin(&original, &original);
    let changed = same_creation_origin(&original, &replacement);
    assert((actual ==> (left is Manual) == (right is Manual)) // checks exact_creation_origin_rule with provenance_comparison_client::check_exact_creation_origin in provenance_comparison::provenance_matches_every_retained_field_and_variant
        && same && !changed);
}

pub fn check_exact_provisioning_origin(left: &AgentOrigin, right: &AgentOrigin) {
    let actual = same_provisioning_origin(left, right);
    let original = AgentOrigin::WorkspaceProfile { index: 7 };
    let replacement = AgentOrigin::WorkspaceProfile { index: 8 };
    let same = same_provisioning_origin(&original, &original);
    let changed = same_provisioning_origin(&original, &replacement);
    assert((actual ==> (left is Manual) == (right is Manual)) // checks exact_provisioning_origin_rule with provenance_comparison_client::check_exact_provisioning_origin in provenance_comparison::provenance_matches_every_retained_field_and_variant
        && same && !changed);
}

pub fn check_exact_agent_creation_provenance(left: &AgentCreationProvenance, right: &AgentCreationProvenance) {
    let actual = same_agent_creation_provenance(left, right);
    let original = AgentCreationProvenance {
        schema_version: 1, agent_id: AgentId("agent".to_owned()), agent_created_at: "first".to_owned(),
        sandbox_id: SandboxId("sandbox".to_owned()), sandbox_created_at: "earlier".to_owned(),
        workspace_id: WorkspaceId("workspace".to_owned()), worktree_id: WorktreeId("tree".to_owned()),
        owner: ResourceOwner::Person { subject: SubjectId("owner".to_owned()) },
        creation_origin: AgentCreationOrigin::Manual, created_by: None,
        provisioning_origin: AgentOrigin::Manual, creation_fingerprint: "fingerprint".to_owned(),
    };
    let changed = AgentCreationProvenance {
        schema_version: 1, agent_id: AgentId("agent".to_owned()), agent_created_at: "first".to_owned(),
        sandbox_id: SandboxId("sandbox".to_owned()), sandbox_created_at: "earlier".to_owned(),
        workspace_id: WorkspaceId("workspace".to_owned()), worktree_id: WorktreeId("tree".to_owned()),
        owner: ResourceOwner::Organization { subject: SubjectId("owner".to_owned()) },
        creation_origin: AgentCreationOrigin::Manual, created_by: None,
        provisioning_origin: AgentOrigin::Manual, creation_fingerprint: "fingerprint".to_owned(),
    };
    let same = same_agent_creation_provenance(&original, &original);
    let different_owner = same_agent_creation_provenance(&original, &changed);
    assert((actual ==> left.schema_version == right.schema_version // checks exact_agent_creation_provenance_rule with provenance_comparison_client::check_exact_agent_creation_provenance in provenance_comparison::provenance_matches_every_retained_field_and_variant
        && left.agent_id.0@ == right.agent_id.0@ && left.agent_created_at@ == right.agent_created_at@
        && left.sandbox_id.0@ == right.sandbox_id.0@ && left.sandbox_created_at@ == right.sandbox_created_at@
        && left.workspace_id.0@ == right.workspace_id.0@ && left.worktree_id.0@ == right.worktree_id.0@
        && left.creation_fingerprint@ == right.creation_fingerprint@
        && (left.owner is Person) == (right.owner is Person)
        && (left.created_by is None) == (right.created_by is None))
        && same && !different_owner);
}

}
