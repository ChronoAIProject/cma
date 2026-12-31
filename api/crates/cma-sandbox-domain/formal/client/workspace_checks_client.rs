use cma_sandbox_domain::profiles::workspace_checks::*;
use cma_sandbox_domain::profiles::common::AgentProfileRef;
use cma_types::AgentProfileId;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_profile_name() {
    let missing = || -> (segment: Option<String>) ensures segment is None { None };
    let missing_repository = workspace_profile_name("", true, missing);
    let missing_name = workspace_profile_name("", false, missing);
    proof { reveal_strlit(""); }
    let expected = match missing_name {
        Err(WorkspaceNameRefusal::Name) => true,
        _ => false,
    };
    assert(expected); // checks workspace_profile_name_rule with workspace_checks_client::check_workspace_profile_name in profile_snapshot_boundary::workspace_profile_name_prefers_explicit_and_strips_git_suffix
    assert(missing_repository is Err);
}

pub fn check_workspace_setup_payload() {
    let marked = "# cma:after-credentials\nQ";
    let payload = workspace_setup_payload(marked);
    proof {
        let prefix = "# cma:after-credentials\n";
        reveal_strlit("# cma:after-credentials\nQ");
        reveal_strlit("# cma:after-credentials\n");
        vstd::string::is_ascii_spec_bytes(marked);
        vstd::string::is_ascii_spec_bytes(prefix);
        assert(marked@ =~= prefix@.push('Q'));
        vstd::utf8::encode_utf8_push(prefix@, 'Q');
        reveal(vstd::utf8::encode_scalar);
        assert(marked.spec_bytes() =~= prefix.spec_bytes().push(b'Q'));
        assert(marked.spec_bytes().skip(24) =~= seq![b'Q']);
    }
    assert(payload is Some && (payload->0)@ == seq![b'Q']); // checks workspace_setup_payload_rule with workspace_checks_client::check_workspace_setup_payload in profile_snapshot_boundary::workspace_profile_reports_first_refusal
}

pub fn check_workspace_agent_profiles() {
    let row = AgentProfileRef { id: AgentProfileId("fixture".to_owned()), revision: 0 };
    let profiles: &[AgentProfileRef] = &[row];
    let valid = workspace_agent_profiles_valid(profiles);
    assert(profiles@.len() == 1 && profiles@[0].revision == 0);
    assert(!workspace_agent_profile_valid(profiles@, 0));
    assert(!valid); // checks workspace_agent_profiles_rule with workspace_checks_client::check_workspace_agent_profiles in profile_snapshot_boundary::workspace_profile_reports_first_refusal
}

pub fn check_workspace_profile_refusal() {
    let empty: &[u8] = &[];
    let commands: &[String] = &[];
    let profiles: &[AgentProfileRef] = &[];
    let accepted = |_: &String| -> (result: bool) ensures result { true };
    let refusal = workspace_profile_refusal(empty, false, commands, profiles, accepted);
    assert(empty@.len() == 0);
    assert(refusal == Some(WorkspaceProfileRefusal::Name)); // checks workspace_profile_refusal_rule with workspace_checks_client::check_workspace_profile_refusal in profile_snapshot_boundary::workspace_profile_reports_first_refusal
}

} // verus!
