use cma_sandbox_domain::profiles::workspace_checks::*;
use cma_sandbox_domain::profiles::common::AgentProfileRef;
use cma_types::AgentProfileId;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_workspace_repository_segment() {
    let empty: &[u8] = &[];
    let slashes: &[u8] = &[b'/', b'/'];
    let nested: &[u8] = &[b'/', b'a', b'/', b'b', b'/'];
    let none = workspace_repository_segment(slashes);
    let selected = workspace_repository_segment(nested);
    assert(slashes@ =~= seq![b'/', b'/']);
    assert(nested@ =~= seq![b'/', b'a', b'/', b'b', b'/']);
    assert(none is None && selected is Some && selected->0@ == seq![b'b']); // checks workspace_repository_segment_rule with workspace_checks_client::check_workspace_repository_segment in profile_snapshot_boundary::workspace_profile_name_prefers_explicit_and_strips_git_suffix
    assert(workspace_repository_segment_rule(empty, None));
}

pub fn check_workspace_profile_name() {
    let missing = || -> (segment: Option<String>) ensures segment is None { None };
    assert(missing.ensures((), None));
    let missing_repository = workspace_profile_name("", true, missing);
    let missing_name = workspace_profile_name("", false, missing);
    proof { reveal_strlit(""); }
    let expected = match missing_name {
        Err(WorkspaceNameRefusal::Name) => true,
        _ => false,
    };
    assert(expected); // checks workspace_profile_name_rule with workspace_checks_client::check_workspace_profile_name in profile_snapshot_boundary::workspace_profile_name_prefers_explicit_and_strips_git_suffix
    assert(missing_repository is Err);
    let parse = || -> (observed: Option<String>)
        ensures observed is Some && observed->0@ == "name.git"@
    { Some("name.git".to_owned()) };
    let witness = Some("name.git".to_owned());
    proof {
        assert(parse.ensures((), witness));
        reveal_strlit("name.git");
        vstd::string::is_ascii_spec_bytes("name.git");
        assert("name.git".spec_bytes() =~= seq![b'n', b'a', b'm', b'e', b'.', b'g', b'i', b't']);
        assert("name.git".spec_bytes().skip(4) =~= seq![b'.', b'g', b'i', b't']);
        assert("name.git".spec_bytes().take(4) =~= seq![b'n', b'a', b'm', b'e']);
        assert(cma_sandbox_domain::profiles::rules::workspace_name_rule(seq![b'n', b'a', b'm', b'e'], true));
    }
    let derived = workspace_profile_name("", true, parse);
    assert(derived is Ok && (derived->Ok_0).0@ == "name.git"@ && (derived->Ok_0).1 == 4);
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
    let commands: &[String] = &["cat <<EOF\nmissing terminator".to_owned()];
    let profiles: &[AgentProfileRef] = &[AgentProfileRef { id: AgentProfileId("fixture".to_owned()), revision: 0 }];
    let invalid = |_: &String| -> (result: bool) ensures !result { false };
    assert(commands@.len() == 1 && profiles@.len() == 1);
    assert(!invalid.ensures((&commands@[0],), true));
    let refusal = workspace_profile_refusal(empty, true, commands, profiles, invalid);
    assert(!workspace_profile_explicit_name(empty, false));
    assert(workspace_profile_explicit_name(empty, true));
    assert(!cma_sandbox_domain::profiles::rules::profile_command_batch_rule(
        commands, 16, WorkspaceProfileRefusal::SetupCount, WorkspaceProfileRefusal::SetupCommand,
        invalid, Ok(()),
    ));
    assert(refusal == Some(WorkspaceProfileRefusal::SetupCommand));
}

} // verus!
