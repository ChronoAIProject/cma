use cma_sandbox_domain::profiles::workspace::{
    same_location_text, same_workspace_location, same_workspace_profile,
    same_workspace_profile_snapshot, public_snapshot_refusal, workspace_commands_for_phase,
    workspace_credential_marker, workspace_github_authority_matches,
    workspace_repository_path_is_pair, workspace_repository_reference_allowed,
    WorkspaceLocation, WorkspaceProfileContent,
    WorkspaceProfileSnapshot,
};
use cma_types::WorkspaceProfileId;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

pub fn check_workspace_credential_marker() {
    let exact = "# cma:after-credentials\n";
    let lookalike = "# cma:after-credentials ";
    proof {
        reveal_strlit("# cma:after-credentials\n");
        reveal_strlit("# cma:after-credentials ");
        vstd::string::is_ascii_spec_bytes(exact);
        vstd::string::is_ascii_spec_bytes(lookalike);
        assert(exact.spec_bytes().len() == 24);
        assert(lookalike.spec_bytes().len() == 24);
        assert(exact.spec_bytes()[23] != lookalike.spec_bytes()[23]);
    }
    let credential = workspace_credential_marker(exact);
    let preparation = workspace_credential_marker(lookalike);
    assert(credential && !preparation); // checks workspace_credential_marker_rule with workspace_profile_equality_client::check_workspace_credential_marker in binding_workspace_profile_equality::workspace_commands_preserve_phase_and_order
}

pub fn check_workspace_command_phase() {
    let original = vec!["".to_owned(), "# cma:after-credentials\n".to_owned(), "".to_owned()];
    let preparation = workspace_commands_for_phase(&original, false);
    let credential = workspace_commands_for_phase(&original, true);
    proof {
        reveal_strlit("");
        reveal_strlit("# cma:after-credentials\n");
        reveal_with_fuel(Seq::filter, 5);
        let items = original@;
        assert(items.drop_last().drop_last().drop_last() =~= Seq::<String>::empty());
        assert(items[0]@ == ""@ && items[1]@ == "# cma:after-credentials\n"@ && items[2]@ == ""@);
    }
    assert(preparation@.len() == 2 && credential@.len() == 1); // checks workspace_command_phase_rule with workspace_profile_equality_client::check_workspace_command_phase in binding_workspace_profile_equality::workspace_commands_preserve_phase_and_order
    assert(preparation@[0]@ == ""@ && preparation@[1]@ == ""@);
    assert(credential@[0]@ == "# cma:after-credentials\n"@);
}

pub fn check_public_snapshot_fields(operation: &str, commit: &str) {
    let refused = public_snapshot_refusal(operation, commit);
    assert(refused is None ==> commit.spec_bytes().len() == 40); // checks public_snapshot_fields_rule with workspace_profile_equality_client::check_public_snapshot_fields in binding_workspace_profile_equality::public_snapshot_and_repository_refusal_precedence
    let missing_operation = public_snapshot_refusal("", "");
    let missing_commit = public_snapshot_refusal("A", "");
    let valid_commit = "0000000000000000000000000000000000000000";
    let accepted = public_snapshot_refusal("A", valid_commit);
    proof {
        reveal_strlit("");
        reveal_strlit("A");
        reveal_strlit("0000000000000000000000000000000000000000");
        vstd::string::is_ascii_spec_bytes("");
        vstd::string::is_ascii_spec_bytes("A");
        vstd::string::is_ascii_spec_bytes(valid_commit);
        assert("A".spec_bytes() =~= seq![b'A']);
        assert(valid_commit.spec_bytes().len() == 40);
        assert forall|i: int| 0 <= i < 40 implies #[trigger] valid_commit.spec_bytes()[i] == b'0' by {}
    }
    assert(missing_operation is Some && missing_operation->0 is OperationId);
    assert(missing_commit is Some && missing_commit->0 is Commit);
    assert(accepted is None);
}

pub fn check_workspace_repository_reference(reference: &str) {
    let allowed = workspace_repository_reference_allowed(Some(reference));
    assert(allowed ==> reference.spec_bytes()[0] != b'-'); // checks workspace_repository_reference_rule with workspace_profile_equality_client::check_workspace_repository_reference in binding_workspace_profile_equality::public_snapshot_and_repository_refusal_precedence
    let omitted = workspace_repository_reference_allowed(None);
    let accepted = workspace_repository_reference_allowed(Some("A"));
    let refused = workspace_repository_reference_allowed(Some("-A"));
    proof {
        reveal_strlit("A");
        reveal_strlit("-A");
        vstd::string::is_ascii_spec_bytes("A");
        vstd::string::is_ascii_spec_bytes("-A");
        assert("A".spec_bytes() =~= seq![b'A']);
        assert("-A".spec_bytes() =~= seq![b'-', b'A']);
    }
    assert(omitted && accepted && !refused);
}

pub fn check_workspace_github_authority() {
    let exact = "https://github.com";
    let allowed = workspace_github_authority_matches(exact);
    let suffixed = "https://github.com:443";
    let refused = workspace_github_authority_matches(suffixed);
    proof {
        reveal_strlit("https://github.com");
        reveal_strlit("https://github.com:443");
        vstd::string::is_ascii_spec_bytes(exact);
        vstd::string::is_ascii_spec_bytes(suffixed);
        assert(exact.spec_bytes().len() == 18);
        assert(suffixed.spec_bytes()[18] == b':');
    }
    assert(allowed && !refused); // checks workspace_github_authority_rule with workspace_profile_equality_client::check_workspace_github_authority in binding_workspace_profile_equality::public_snapshot_and_repository_refusal_precedence
}

pub fn check_workspace_repository_path() {
    let pair = "/a/b";
    let too_many = "/a/b/c";
    let keep = workspace_repository_path_is_pair(pair);
    let refuse = workspace_repository_path_is_pair(too_many);
    proof {
        reveal_strlit("/a/b");
        reveal_strlit("/a/b/c");
        vstd::string::is_ascii_spec_bytes(pair);
        vstd::string::is_ascii_spec_bytes(too_many);
        assert(pair.spec_bytes() =~= seq![b'/', b'a', b'/', b'b']);
        assert(too_many.spec_bytes() =~= seq![b'/', b'a', b'/', b'b', b'/', b'c']);
        reveal_with_fuel(cma_sandbox_domain::profiles::workspace::workspace_repository_segment_count, 8);
    }
    assert(keep && !refuse); // checks workspace_repository_path_rule with workspace_profile_equality_client::check_workspace_repository_path in binding_workspace_profile_equality::workspace_repository_paths_count_only_nonempty_segments
}

}
