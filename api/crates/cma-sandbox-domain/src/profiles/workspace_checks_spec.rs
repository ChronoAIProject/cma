use super::rules::workspace_name_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

#[verifier::prophetic]
pub open spec fn workspace_name_observation_defined(
    explicit: &str, git: bool, segment: impl FnOnce() -> Option<String>,
) -> bool {
    explicit@.len() == 0 && git ==> segment.requires(())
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
pub open spec fn workspace_profile_name_rule(
    explicit: &str, git: bool, segment: impl FnOnce() -> Option<String>,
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

} // verus!
