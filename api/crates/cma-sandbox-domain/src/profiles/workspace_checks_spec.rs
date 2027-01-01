use super::rules::{profile_command_batch_rule, profile_command_checks_defined, workspace_name_rule};
use super::workspace::{workspace_credential_marker_bytes, workspace_marked_for_credentials};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn workspace_repository_segment_at(path: Seq<u8>, start: int, end: int) -> bool {
    &&& 0 < start < end <= path.len()
    &&& path[0] == b'/'
    &&& path[start - 1] == b'/'
    &&& forall|i: int| start <= i < end ==> #[trigger] path[i] != b'/'
    &&& forall|i: int| end <= i < path.len() ==> #[trigger] path[i] == b'/'
}

pub open spec fn workspace_repository_segment_rule(path: &[u8], result: Option<&[u8]>) -> bool {
    match result {
        None => path@.len() == 0 || path@[0] != b'/'
            || (forall|i: int| 0 <= i < path@.len() ==> #[trigger] path@[i] == b'/'),
        Some(segment) => exists|start: int, end: int|
            #[trigger] workspace_repository_segment_at(path@, start, end)
            && segment@ == path@.subrange(start, end),
    }
}

pub open spec fn workspace_segment_text(observed: Option<String>) -> Option<Seq<char>> {
    match observed {
        Some(segment) => Some(segment@),
        None => None,
    }
}

#[verifier::prophetic]
pub open spec fn workspace_name_observation_defined<Observe: FnOnce() -> Option<String>>(
    explicit: &str, git: bool, segment: Observe,
) -> bool {
    explicit@.len() == 0 && git ==> {
        &&& segment.requires(())
        &&& exists|observed: Option<String>| #[trigger] segment.ensures((), observed)
        &&& forall|left: Option<String>, right: Option<String>|
            #[trigger] segment.ensures((), left) && #[trigger] segment.ensures((), right)
                ==> workspace_segment_text(left) == workspace_segment_text(right)
    }
}

pub open spec fn workspace_repository_name_bytes(raw: Seq<u8>) -> Seq<u8> {
    let cut = raw.len() as int - 4;
    if cut >= 0 && raw.skip(cut) =~= seq![b'.', b'g', b'i', b't'] {
        raw.take(cut)
    } else {
        raw
    }
}

pub open spec fn workspace_selected_name(
    raw: Seq<char>, bytes: Seq<u8>, result: Result<(String, usize), WorkspaceNameRefusal>,
) -> bool {
    match result {
        Ok((name, end)) => {
            &&& workspace_name_rule(bytes, true)
            &&& name@ == raw
            &&& end == bytes.len()
            &&& bytes == vstd::utf8::encode_utf8(raw).take(end as int)
        },
        Err(refusal) => refusal == WorkspaceNameRefusal::Name && workspace_name_rule(bytes, false),
    }
}

#[verifier::prophetic]
pub open spec fn workspace_profile_name_rule<Observe: FnOnce() -> Option<String>>(
    explicit: &str, git: bool, segment: Observe,
    result: Result<(String, usize), WorkspaceNameRefusal>,
) -> bool {
    if explicit@.len() > 0 {
        workspace_selected_name(explicit@, explicit.spec_bytes(), result)
    } else if !git {
        result == Err(WorkspaceNameRefusal::Name)
    } else {
        match result {
            Err(WorkspaceNameRefusal::Repository) => segment.ensures((), None),
            _ => exists|observed: String| #[trigger] segment.ensures((), Some(observed))
                && workspace_selected_name(observed@, workspace_repository_name_bytes(vstd::utf8::encode_utf8(observed@)), result),
        }
    }
}


pub open spec fn workspace_setup_payload_rule(command: &str, payload: Option<&[u8]>) -> bool {
    let bytes = command.spec_bytes();
    if bytes.len() > 4096 {
        payload is None
    } else {
        let offset = if workspace_marked_for_credentials(command@) {
            workspace_credential_marker_bytes().len() as int
        } else {
            0
        };
        payload is Some && (payload->0)@ == bytes.skip(offset)
    }
}

pub open spec fn same_workspace_agent_profile(left: AgentProfileRef, right: AgentProfileRef) -> bool {
    left.id.0@ == right.id.0@ && left.revision == right.revision
}

pub open spec fn workspace_agent_profile_valid(profiles: Seq<AgentProfileRef>, index: int) -> bool {
    profiles[index].revision != 0 && forall|prior: int| 0 <= prior < index
        ==> !(#[trigger] same_workspace_agent_profile(profiles[prior], profiles[index]))
}

pub open spec fn workspace_agent_profiles_rule(profiles: &[AgentProfileRef], allowed: bool) -> bool {
    allowed <==> forall|i: int| 0 <= i < profiles@.len() ==> #[trigger] workspace_agent_profile_valid(profiles@, i)
}

pub open spec fn workspace_profile_explicit_name(name: &[u8], git: bool) -> bool {
    if name@.len() == 0 { git } else { workspace_name_rule(name@, true) }
}

#[verifier::prophetic]
pub open spec fn workspace_profile_checks_defined<'a, Check: Fn(&'a String) -> bool>(
    name: &[u8], git: bool, commands: &'a [String], validate: Check,
) -> bool {
    workspace_profile_explicit_name(name, git) ==> profile_command_checks_defined(commands, 16, validate)
}

#[verifier::prophetic]
pub open spec fn workspace_profile_refusal_rule<'a, Check: Fn(&'a String) -> bool>(
    name: &[u8], git: bool, commands: &'a [String], profiles: &[AgentProfileRef],
    validate: Check, refusal: Option<WorkspaceProfileRefusal>,
) -> bool {
    use WorkspaceProfileRefusal::*;
    if !workspace_profile_explicit_name(name, git) {
        refusal == Some(Name)
    } else {
        match refusal {
            Some(SetupCount | SetupCommand) =>
                profile_command_batch_rule(commands, 16, SetupCount, SetupCommand, validate, Err(refusal->0)),
            _ => {
                &&& profile_command_batch_rule(commands, 16, SetupCount, SetupCommand, validate, Ok(()))
                &&& if profiles@.len() > 8 {
                    refusal == Some(AgentProfileCount)
                } else if workspace_agent_profiles_rule(profiles, false) {
                    refusal == Some(AgentProfileReference)
                } else {
                    refusal is None
                }
            },
        }
    }
}

} // verus!
