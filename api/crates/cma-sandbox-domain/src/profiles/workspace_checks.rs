use super::common::AgentProfileRef;
use super::rules::{require_profile_command_batch, workspace_name, MAX_COMMAND_BYTES};
use super::workspace::{workspace_credential_marker, AFTER_CREDENTIALS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_checks_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceNameRefusal {
    Name,
    Repository,
}

/// Borrow the last nonempty component of the slash-delimited parsed URL path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_repository_segment_rule(path, result)))]
pub fn workspace_repository_segment(path: &[u8]) -> Option<&[u8]> {
    if path.is_empty() || path[0] != b'/' {
        return None;
    }
    let mut end = path.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= end <= path.len(), path.len() > 0, path[0] == b'/',
            forall|i: int| end <= i < path@.len() ==> #[trigger] path@[i] == b'/',
        decreases end,
    ))]
    while end > 1 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 1 {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(forall|i: int| 0 <= i < path@.len() ==> #[trigger] path@[i] == b'/');
        }
        return None;
    }
    let mut start = end;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= start <= end <= path.len(), end > 1,
            path[0] == b'/', path[end - 1] != b'/',
            forall|i: int| end <= i < path@.len() ==> #[trigger] path@[i] == b'/',
            forall|i: int| start <= i < end ==> #[trigger] path@[i] != b'/',
        decreases start,
    ))]
    while start > 1 && path[start - 1] != b'/' {
        start -= 1;
    }
    let component = &path[start..end];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(path[start - 1] == b'/');
        assert(start < end);
        assert(component@ =~= path@.subrange(start as int, end as int));
        assert(workspace_repository_segment_at(path@, start as int, end as int));
    }
    Some(component)
}

/// Select an explicit directory component or use the last nonempty parsed repository segment.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires workspace_name_observation_defined(explicit, git, segment),
    ensures workspace_profile_name_rule(explicit, git, segment, result),
))]
pub fn workspace_profile_name(
    explicit: &str,
    git: bool,
    segment: impl FnOnce() -> Option<String>,
) -> Result<(String, usize), WorkspaceNameRefusal> {
    if !explicit.is_empty() {
        let bytes = explicit.as_bytes();
        let result = if workspace_name(bytes) {
            Ok((explicit.to_owned(), bytes.len()))
        } else {
            Err(WorkspaceNameRefusal::Name)
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@ =~= explicit.spec_bytes());
            assert(bytes@.take(bytes@.len() as int) =~= bytes@);
            assert(workspace_selected_name(explicit@, explicit.spec_bytes(), result));
        }
        return result;
    }
    if !git {
        return Err(WorkspaceNameRefusal::Name);
    }
    let observation = segment();
    let Some(segment_text) = observation else {
        return Err(WorkspaceNameRefusal::Repository);
    };
    let bytes = segment_text.as_str().as_bytes();
    let end = bytes.len();
    let shortened = end >= 4
        && bytes[end - 4] == b'.'
        && bytes[end - 3] == b'g'
        && bytes[end - 2] == b'i'
        && bytes[end - 1] == b't';
    let name_end = if shortened { end - 4 } else { end };
    let stem = &bytes[0..name_end];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@ =~= vstd::utf8::encode_utf8(segment_text@));
        if shortened {
            assert(bytes@.skip(end as int - 4) =~= seq![b'.', b'g', b'i', b't']);
        }
        assert(stem@ =~= workspace_repository_name_bytes(vstd::utf8::encode_utf8(segment_text@)));
        assert(segment.ensures((), Some(segment_text)));
    }
    if !workspace_name(stem) {
        return Err(WorkspaceNameRefusal::Name);
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original_segment = segment_text; }
    let result = Ok((segment_text, name_end));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stem@ =~= bytes@.take(name_end as int));
        assert(workspace_selected_name(original_segment@, stem@, result));
    }
    result
}

/// Apply the original byte limit before skipping the initial credential marker.
#[cfg_attr(verus_keep_ghost, verus_spec(payload => ensures workspace_setup_payload_rule(command, payload)))]
pub fn workspace_setup_payload(command: &str) -> Option<&[u8]> {
    let bytes = command.as_bytes();
    if bytes.len() > MAX_COMMAND_BYTES {
        return None;
    }
    let marked = workspace_credential_marker(command);
    let payload = if marked {
        let mark = AFTER_CREDENTIALS.as_bytes();
        let payload = &bytes[mark.len()..bytes.len()];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(mark@ == workspace_credential_marker_bytes());
            assert(bytes@ =~= command.spec_bytes());
            assert(payload@ =~= bytes@.skip(mark.len() as int));
        }
        payload
    } else {
        bytes
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@ =~= command.spec_bytes());
        assert(bytes@.skip(0) =~= bytes@);
        assert(marked == workspace_marked_for_credentials(command@));
        assert(workspace_setup_payload_rule(command, Some(payload)));
    }
    Some(payload)
}

/// Validate the original IDs and revisions within the bounded profile list.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_agent_profiles_rule(profiles, allowed)))]
pub fn workspace_agent_profiles_valid(profiles: &[AgentProfileRef]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= profiles.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] workspace_agent_profile_valid(profiles@, i),
        decreases profiles.len() - index,
    ))]
    while index < profiles.len() {
        let profile = &profiles[index];
        if profile.revision == 0 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!workspace_agent_profile_valid(profiles@, index as int));
            }
            return false;
        }
        let mut prior = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant prior <= index < profiles.len(),
                profile == &profiles@[index as int],
                profile.revision != 0,
                forall|i: int| 0 <= i < index ==> #[trigger] workspace_agent_profile_valid(profiles@, i),
                forall|i: int| 0 <= i < prior
                    ==> !(#[trigger] same_workspace_agent_profile(profiles@[i], profiles@[index as int])),
            decreases index - prior,
        ))]
        while prior < index {
            let other = &profiles[prior];
            if profile.revision == other.revision && profile.id.0.as_str() == other.id.0.as_str() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(same_workspace_agent_profile(profiles@[prior as int], profiles@[index as int]));
                    assert(!workspace_agent_profile_valid(profiles@, index as int));
                }
                return false;
            }
            prior += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(workspace_agent_profile_valid(profiles@, index as int));
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceProfileRefusal {
    Name,
    SetupCount,
    SetupCommand,
    AgentProfileCount,
    AgentProfileReference,
}

/// Check stored Workspace Profile fields after the location has been accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    requires workspace_profile_checks_defined(name, git, commands, validate),
    ensures workspace_profile_refusal_rule(name, git, commands, profiles, validate, refusal),
))]
pub fn workspace_profile_refusal<'a>(
    name: &[u8],
    git: bool,
    commands: &'a [String],
    profiles: &[AgentProfileRef],
    validate: impl Fn(&'a String) -> bool,
) -> Option<WorkspaceProfileRefusal> {
    use WorkspaceProfileRefusal::*;

    if !(if name.is_empty() { git } else { workspace_name(name) }) {
        return Some(Name);
    }
    let setup = require_profile_command_batch(commands, 16, SetupCount, SetupCommand, validate);
    if let Err(refusal) = setup {
        return Some(refusal);
    }
    if profiles.len() > 8 {
        return Some(AgentProfileCount);
    }
    if !workspace_agent_profiles_valid(profiles) {
        return Some(AgentProfileReference);
    }
    None
}
