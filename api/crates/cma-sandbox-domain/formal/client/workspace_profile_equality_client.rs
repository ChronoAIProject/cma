use cma_sandbox_domain::profiles::workspace::{
    same_location_text, same_workspace_location, same_workspace_profile,
    same_workspace_profile_snapshot, WorkspaceLocation, WorkspaceProfileContent,
    WorkspaceProfileSnapshot,
};
use cma_types::WorkspaceProfileId;
use vstd::prelude::*;

verus! {

pub fn check_location_text_equality(left: &Option<String>, right: &Option<String>) {
    let equal = same_location_text(left, right);
    assert(equal ==> (left is Some) == (right is Some)); // checks location_text_equality_rule with workspace_profile_equality_client::check_location_text_equality in binding_workspace_profile_equality::workspace_location_preserves_an_explicit_reference
    assert(equal && left is Some ==> left->0@ == right->0@);
    let none = None;
    let explicit = Some("".to_owned());
    let same = same_location_text(&none, &none);
    let distinct = same_location_text(&none, &explicit);
    assert(same && !distinct);
}

pub fn check_workspace_location_equality(left: &WorkspaceLocation, right: &WorkspaceLocation) {
    let equal = same_workspace_location(left, right);
    assert(equal ==> match (left, right) { (WorkspaceLocation::PublicRepositorySnapshot { operation_id: left, .. }, WorkspaceLocation::PublicRepositorySnapshot { operation_id: right, .. }) => left@ == right@, (WorkspaceLocation::PublicRepositorySnapshot { .. }, _) => false, _ => true }); // checks workspace_location_equality_rule with workspace_profile_equality_client::check_workspace_location_equality in binding_workspace_profile_equality::workspace_location_preserves_the_public_operation
    let first = WorkspaceLocation::PublicRepositorySnapshot {
        url: "https://github.com/example/project".to_owned(),
        commit: "0000000000000000000000000000000000000000".to_owned(),
        operation_id: "original".to_owned(),
    };
    let next = WorkspaceLocation::PublicRepositorySnapshot {
        url: "https://github.com/example/project".to_owned(),
        commit: "0000000000000000000000000000000000000000".to_owned(),
        operation_id: "replacement".to_owned(),
    };
    proof {
        reveal_strlit("original");
        reveal_strlit("replacement");
    }
    let replay = same_workspace_location(&first, &first);
    let distinct = same_workspace_location(&first, &next);
    assert(replay && !distinct);
}

pub fn check_workspace_profile_equality(left: &WorkspaceProfileContent, right: &WorkspaceProfileContent) {
    let equal = same_workspace_profile(left, right);
    assert(equal ==> left.name@ == right.name@); // checks workspace_profile_equality_rule with workspace_profile_equality_client::check_workspace_profile_equality in binding_workspace_profile_equality::workspace_profile_preserves_order_and_reference_revision
    assert(equal ==> left.setup_commands@.len() == right.setup_commands@.len()
        && left.agent_profiles@.len() == right.agent_profiles@.len());
    let first = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory { name: "workspace".to_owned() },
        name: "workspace".to_owned(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    let next = WorkspaceProfileContent {
        location: WorkspaceLocation::Directory { name: "workspace".to_owned() },
        name: "replacement".to_owned(),
        setup_commands: Vec::new(),
        agent_profiles: Vec::new(),
    };
    proof {
        reveal_strlit("workspace");
        reveal_strlit("replacement");
    }
    let replay = same_workspace_profile(&first, &first);
    let different = same_workspace_profile(&first, &next);
    assert(replay && !different);
}

pub fn check_workspace_profile_snapshot_equality(
    left: &WorkspaceProfileSnapshot, right: &WorkspaceProfileSnapshot,
) {
    let equal = same_workspace_profile_snapshot(left, right);
    assert(equal ==> left.digest@ == right.digest@); // checks workspace_profile_snapshot_equality_rule with workspace_profile_equality_client::check_workspace_profile_snapshot_equality in binding_workspace_profile_equality::workspace_snapshot_preserves_identity_and_full_content
    assert(equal ==> left.id.0@ == right.id.0@ && left.revision == right.revision
        && left.content.name@ == right.content.name@);
    let original = WorkspaceProfileSnapshot {
        id: WorkspaceProfileId("wsp_original".to_owned()),
        revision: 1,
        digest: "original-digest".to_owned(),
        content: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory { name: "workspace".to_owned() },
            name: "workspace".to_owned(),
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        },
    };
    let replacement = WorkspaceProfileSnapshot {
        id: WorkspaceProfileId("wsp_original".to_owned()),
        revision: 1,
        digest: "original-digest".to_owned(),
        content: WorkspaceProfileContent {
            location: WorkspaceLocation::Directory { name: "workspace".to_owned() },
            name: "replacement".to_owned(),
            setup_commands: Vec::new(),
            agent_profiles: Vec::new(),
        },
    };
    proof {
        reveal_strlit("workspace");
        reveal_strlit("replacement");
    }
    let replay = same_workspace_profile_snapshot(&original, &original);
    let different = same_workspace_profile_snapshot(&original, &replacement);
    assert(replay && !different);
}

}
