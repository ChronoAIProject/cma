use super::rules::workspace_name;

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
