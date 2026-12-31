use crate::enforcement::{lowercase_hex, matches_at, same_bytes};

verus! {

pub open spec fn home_binding_retry_rule(
    observed: Option<HomeBindingRecord<'_>>, expected: HomeBindingRecord<'_>,
) -> bool {
    match observed {
        None => false,
        Some(actual) => {
            &&& (actual.version, actual.generation) == (expected.version, expected.generation)
            &&& same_bytes(actual.sandbox@, expected.sandbox@)
            &&& same_bytes(actual.home@, expected.home@)
            &&& match (actual.restore, expected.restore) {
                (Some(a), Some(b)) => a.1 == b.1 && same_bytes(a.0@, b.0@),
                _ => actual.restore.is_none() && expected.restore.is_none(),
            }
        }
    }
}

pub open spec fn home_binding_publish_rule<Path>(
    initial: bool, temporary: Path, canonical: Path, effect: HomeBindingPublish<Path>,
) -> bool {
    &&& (effect is Link <==> initial)
    &&& (effect is Link ==> effect == HomeBindingPublish::Link(temporary, canonical))
    &&& (effect is Replace ==> effect == HomeBindingPublish::Replace(temporary, canonical))
}

pub open spec fn home_link_action_rule<Error>(
    observed: HomeLinkResult<Error>, action: HomeLinkAction<Error>,
) -> bool {
    &&& (action is RemoveStage <==> observed is Published)
    &&& (action is InspectBinding <==> observed is Exists)
    &&& (action is Refuse <==> observed is Failed)
    &&& match (observed, action) {
        (HomeLinkResult::Exists(error), HomeLinkAction::InspectBinding(retained))
        | (HomeLinkResult::Failed(error), HomeLinkAction::Refuse(retained)) => error == retained,
        _ => true,
    }
}

pub open spec fn home_binding_suffix_rule(
    intended: Seq<u8>, staged: Seq<u8>, offset: Option<usize>,
) -> bool {
    &&& (offset.is_some() <==> matches_at(intended, staged, 0))
    &&& (offset.is_some() ==> offset.unwrap() == staged.len())
}

pub open spec fn home_binding_size_rule(observed: u64, valid: bool) -> bool {
    valid <==> observed <= 4096
}

pub open spec fn home_generation_rule(observed: u64, generation: u64, current: bool) -> bool {
    current <==> (observed <= generation && generation <= observed)
}

pub open spec fn home_temporary_candidate(name: Seq<u8>) -> bool {
    let width = name.len() - 10;
    &&& (width == 32 || width == 64)
    &&& matches_at(name, b".home-"@, 0)
    &&& matches_at(name, b".tmp"@, name.len() - 4)
    &&& lowercase_hex(name.subrange(6, name.len() - 4), width)
}

pub open spec fn home_temporary_rule(name: Option<&[u8]>, entry: HomeTemporary) -> bool {
    &&& (entry is InvalidEncoding <==> name.is_none())
    &&& (entry is Canonical <==> name.is_some() && same_bytes(name.unwrap()@, b"binding.json"@))
    &&& (entry is Staged <==> name.is_some() && home_temporary_candidate(name.unwrap()@))
    &&& (entry is Unknown <==> name.is_some()
        && !same_bytes(name.unwrap()@, b"binding.json"@)
        && !home_temporary_candidate(name.unwrap()@))
}

pub open spec fn home_inventory_count_rule(index: usize, fits: bool) -> bool {
    fits <==> index <= 31
}

pub open spec fn home_initial_entry_rule(name: Seq<u8>, entry: HomeInitialEntry) -> bool {
    &&& (entry is Writer <==> same_bytes(name, b"workspace-removal-writer-v1.lock"@))
    &&& (entry is Directory <==> same_bytes(name, b"home-binding"@))
    &&& (entry is Occupied <==> !same_bytes(name, b"workspace-removal-writer-v1.lock"@)
        && !same_bytes(name, b"home-binding"@))
}

pub open spec fn home_record_metadata_rule(
    regular: bool, symlink: bool, length: u64, valid: bool,
) -> bool {
    valid <==> regular && !symlink && length <= 4096
}

pub open spec fn home_binding_read_limit_rule(limit: u64) -> bool {
    limit == 4097
}

pub open spec fn home_directory_rule<Error>(
    observed: HomeDirectoryObservation<Error>, action: HomeDirectoryAction<Error>,
) -> bool {
    &&& (action is Read <==> observed == HomeDirectoryObservation::Found { directory: true, symlink: false })
    &&& (action is Invalid <==> observed is Found && !(observed == HomeDirectoryObservation::Found { directory: true, symlink: false }))
    &&& (action is Absent <==> observed is Missing)
    &&& (action is Failed <==> observed is Failed)
    &&& match (observed, action) {
        (HomeDirectoryObservation::Failed(error), HomeDirectoryAction::Failed(retained)) => error == retained,
        _ => true,
    }
}

pub open spec fn home_read_step_rule(root: bool, present: bool, action: HomeReadStep) -> bool {
    &&& (action is Absent <==> !present)
    &&& (action is InspectDirectory <==> present && root)
    &&& (action is ReadBinding <==> present && !root)
}

pub open spec fn home_initial_writer_rule(file: bool, symlink: bool, length: u64, allowed: bool) -> bool {
    allowed <==> (file && !symlink && length == 0)
}

pub open spec fn fresh_home_binding_rule<Sandbox, Home, Restore>(
    sandbox: Sandbox, home: Home, generation: u64,
    binding: FreshHomeBinding<Sandbox, Home, Restore>,
) -> bool {
    &&& (binding.sandbox, binding.home, binding.generation) == (sandbox, home, generation)
    &&& binding.version == 2
    &&& binding.restore.is_none()
}

}
