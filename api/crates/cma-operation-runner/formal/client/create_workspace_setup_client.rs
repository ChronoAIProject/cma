use cma_operation_runner::fenced_timeout::create_workspace_setup::*;
use cma_sandbox_domain::{lease::{ActiveOpLease, lease_facts}, status::WorkspaceStatus};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_initialize_request_plan(lease: &ActiveOpLease)
    requires lease_facts(lease).1 is CreateWorkspace,
{
    let source = InitializeSource::Snapshot { url: "repo", reference: Some("branch"), recorded_commit: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") };
    let invalid = InitializeSource::Snapshot { url: "repo", reference: Some("branch"), recorded_commit: Some("wrong") };
    let location = InitializeProfileLocation::Snapshot { connection: Some("connection") };
    let execution = InitializeExecution { clone_depth: 7, command_seconds: 10, total_seconds: 300 };
    let denied = initialize_request_plan(WorkspaceStatus::Ready, lease, "workspace", "project", invalid, location, None, InitializeProvenance::Read(Err::<u64,u64>(9)));
    let first = initialize_request_plan::<u64,u64>(WorkspaceStatus::Preparing, lease, "workspace", "project", invalid, location, None, InitializeProvenance::Unread);
    let provenance = initialize_request_plan(WorkspaceStatus::Preparing, lease, "workspace", "project", invalid, location, None, InitializeProvenance::Read(Err::<u64,u64>(9)));
    let invalid_commit = initialize_request_plan::<u64,u64>(WorkspaceStatus::Preparing, lease, "workspace", "project", invalid, location, None, InitializeProvenance::Read(Ok(11)));
    let missing = initialize_request_plan::<u64,u64>(WorkspaceStatus::Preparing, lease, "workspace", "project", source, location, None, InitializeProvenance::Read(Ok(11)));
    let build = initialize_request_plan::<u64,u64>(WorkspaceStatus::Preparing, lease, "workspace", "project", source, location, Some(execution), InitializeProvenance::Read(Ok(11)));
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(40, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(40, |_: int| b'a'));
        reveal_strlit("wrong"); is_ascii_spec_bytes("wrong");
        reveal_strlit("branch");
    }
    let ghost facts = lease_facts(lease);
    assert(denied is Conflict && first is ResolveProvenance && (provenance matches InitializeRequestAction::ProvenanceRefused(9)) && invalid_commit is InvalidSourceCommit && missing is MissingExecution && (build matches InitializeRequestAction::Build(plan) && (plan.source matches InitializeSourcePlan::Snapshot { reference: Some(pin), .. } && pin@ == "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@) && plan.connection == Some("connection") && plan.clone_depth == 7 && plan.command_seconds == 10 && plan.total_seconds == 180 && plan.operation@ == facts.0 && plan.write_fence == facts.2 && plan.action@ == "initialize-workspace"@ && plan.provenance == 11)); // checks initialize_request_plan_result with create_workspace_setup_client::check_initialize_request_plan in create_workspace_setup::initialize_request_preserves_admission_source_and_fence_order
}

pub fn check_initialize_commands(preparation: Vec<String>, credentials: Vec<String>) {
    let ghost expected = preparation@ + credentials@;
    let commands = initialize_commands(preparation, credentials);
    assert(commands@ == expected); // checks initialize_commands_result with create_workspace_setup_client::check_initialize_commands in create_workspace_setup::initialization_commands_keep_preparation_before_credentials
}

pub fn check_workspace_resolved_commit() {
    let accepted = workspace_resolved_commit("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    let long = workspace_resolved_commit("9999999999999999999999999999999999999999999999999999999999999999");
    let boundary = workspace_resolved_commit("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF");
    let invalid_byte = workspace_resolved_commit("GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG");
    let refused = workspace_resolved_commit("wrong");
    proof {
        reveal_strlit("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"@ =~= Seq::new(40, |_: int| 'A'));
        is_ascii_spec_bytes("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".spec_bytes() =~= Seq::new(40, |_: int| b'A'));
        reveal_strlit("9999999999999999999999999999999999999999999999999999999999999999");
        assert("9999999999999999999999999999999999999999999999999999999999999999"@ =~= Seq::new(64, |_: int| '9'));
        is_ascii_spec_bytes("9999999999999999999999999999999999999999999999999999999999999999");
        assert("9999999999999999999999999999999999999999999999999999999999999999".spec_bytes() =~= Seq::new(64, |_: int| b'9'));
        reveal_strlit("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF");
        assert("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF"@ =~= Seq::new(40, |_: int| 'F'));
        is_ascii_spec_bytes("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF");
        assert("FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF".spec_bytes() =~= Seq::new(40, |_: int| b'F'));
        reveal_strlit("GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG");
        assert("GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG"@ =~= Seq::new(40, |_: int| 'G'));
        is_ascii_spec_bytes("GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG");
        assert("GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG".spec_bytes()[0] == b'G');
        reveal_strlit("wrong"); is_ascii_spec_bytes("wrong");
    }
    assert((accepted matches Some(bytes) && bytes@ =~= Seq::new(40, |_: int| b'a')) && (long matches Some(bytes) && bytes@ =~= Seq::new(64, |_: int| b'9')) && (boundary matches Some(bytes) && bytes@ =~= Seq::new(40, |_: int| b'f')) && invalid_byte is None && refused is None); // checks workspace_resolved_commit_result with create_workspace_setup_client::check_workspace_resolved_commit in create_workspace_setup::resolved_commit_normalizes_only_valid_hex
}

pub fn check_initialized_commit_plan() {
    let snapshot = initialized_commit_plan(InitializeStoredSource::Snapshot, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Some(9u64));
    let public = initialized_commit_plan(InitializeStoredSource::PublicSnapshot, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", None::<u64>);
    let other = initialized_commit_plan(InitializeStoredSource::Other, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Some(9u64));
    let invalid = initialized_commit_plan(InitializeStoredSource::Snapshot, "wrong", Some(9u64));
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(40, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(40, |_: int| b'a'));
        reveal_strlit("wrong"); is_ascii_spec_bytes("wrong");
    }
    assert((snapshot matches Some(plan) && plan.source matches InitializeSourceWrite::Replace(Some(9))) && (public matches Some(plan) && plan.source matches InitializeSourceWrite::Replace(None)) && (other matches Some(plan) && plan.source is Keep) && invalid is None); // checks initialized_commit_plan_result with create_workspace_setup_client::check_initialized_commit_plan in create_workspace_setup::initialized_commit_changes_only_selected_source_fields
}

pub fn check_initialization_owner_reply() {
    let received = initialization_owner_reply::<u64,u64>(Some(Ok(7)),9);
    let error = initialization_owner_reply::<u64,u64>(Some(Err(8)),9);
    let expired = initialization_owner_reply::<u64,u64>(None,9);
    assert(received == Ok(7) && error == Err(8) && expired == Err(9)); // checks initialization_owner_reply_result with create_workspace_setup_client::check_initialization_owner_reply in create_workspace_setup::owner_expiry_keeps_distinct_reply_error
}

pub fn check_initialization_timed_reply() {
    let completed = initialization_timed_reply::<u64,u64>(Ok(7));
    let expired = initialization_timed_reply::<u64,u64>(Err(9));
    assert(completed == Ok(Some(7)) && expired == Err(9)); // checks initialization_timed_reply_result with create_workspace_setup_client::check_initialization_timed_reply in create_workspace_setup::outer_timeout_keeps_the_original_error
}

pub fn check_retained_workspace_pod_read() {
    let captured = retained_workspace_pod_read::<u64,u64>(Ok(Ok(Some(7))));
    let absent = retained_workspace_pod_read::<u64,u64>(Ok(Ok(None)));
    let provider = retained_workspace_pod_read::<u64,u64>(Ok(Err(11)));
    let elapsed = retained_workspace_pod_read::<u64,u64>(Err(13));
    assert(captured == Ok(Some(7)) && absent == Ok(None) && provider == Err(11) && elapsed == Err(13)); // checks retained_workspace_pod_read_result with create_workspace_setup_client::check_retained_workspace_pod_read in create_workspace_setup::workspace_pod_read_keeps_both_error_layers
}

}
