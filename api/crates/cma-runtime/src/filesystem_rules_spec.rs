use crate::enforcement::same_bytes;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn path_part_matches(left: PathPart<'_>, right: PathPart<'_>) -> bool {
    match (left, right) {
        (PathPart::Normal(a), PathPart::Normal(b)) | (PathPart::Prefix(a), PathPart::Prefix(b)) =>
            same_bytes(a@, b@),
        (PathPart::Root, PathPart::Root)
        | (PathPart::Current, PathPart::Current)
        | (PathPart::Parent, PathPart::Parent) => true,
        _ => false,
    }
}

pub open spec fn exact_path_part_rule(left: PathPart<'_>, right: PathPart<'_>, matched: bool) -> bool {
    &&& (matched && left is Normal ==> right is Normal)
    &&& (matched && !(left is Normal && !(right is Normal)) ==> path_part_matches(left, right))
    &&& (path_part_matches(left, right) ==> matched)
}

pub open spec fn path_window(
    left: Seq<PathPart<'_>>, left_start: int, right: Seq<PathPart<'_>>, right_start: int, count: int,
) -> bool {
    &&& 0 <= left_start && 0 <= right_start && 0 <= count
    &&& left_start + count <= left.len() && right_start + count <= right.len()
    &&& (forall|i: int| 0 <= i < count ==>
        path_part_matches(#[trigger] left[left_start + i], #[trigger] right[right_start + i]))
}

pub open spec fn path_component_window_rule(
    left: &[PathPart<'_>], left_start: usize, right: &[PathPart<'_>], right_start: usize,
    count: usize, matched: bool,
) -> bool {
    let exact = path_window(left@, left_start as int, right@, right_start as int, count as int);
    &&& (matched ==> count as int <= left@.len())
    &&& (matched && count as int <= left@.len() ==> exact)
    &&& (exact ==> matched)
}

pub open spec fn public_home_prefix(home: Seq<PathPart<'_>>) -> int {
    if home.len() == 3
        && path_window(home, 0, seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")], 0, 3)
    {
        2
    } else {
        home.len() as int
    }
}

pub open spec fn runtime_root_coverage_rule(
    home: &[PathPart<'_>], root: &[PathPart<'_>], requested: &[PathPart<'_>], remove: bool, private: bool,
) -> bool {
    let prefix = public_home_prefix(home@);
    let contained = path_window(root@, 0, home@, 0, prefix);
    let at_or_inside = path_window(requested@, 0, root@, prefix, root@.len() - prefix);
    let ancestor = path_window(root@, prefix, requested@, 0, requested@.len() as int);
    &&& (private ==> contained)
    &&& (private && contained ==> at_or_inside || (remove && ancestor))
    &&& (contained && (at_or_inside || (remove && ancestor)) ==> private)
}

pub open spec fn runtime_state_coverage_rule(
    home: &[PathPart<'_>], state: &[PathPart<'_>], checkpoint: &[PathPart<'_>],
    requested: &[PathPart<'_>], remove: bool, private: bool,
) -> bool {
    let state_private = runtime_root_coverage_rule(home, state, requested, remove, true);
    let checkpoint_private = runtime_root_coverage_rule(home, checkpoint, requested, remove, true);
    &&& (private && !state_private ==> checkpoint_private)
    &&& (private && state_private ==> state_private || checkpoint_private)
    &&& (state_private || checkpoint_private ==> private)
}

pub open spec fn observed_relative_path_rule(
    original: &str, converted: Option<&str>, components: &[PathPart<'_>], allowed: bool,
) -> bool {
    let exact = converted is Some && converted->Some_0@ == original@;
    let bytes = original.spec_bytes();
    let envelope = 1 <= bytes.len() <= 1024
        && (forall|i: int| 0 <= i < bytes.len() ==> !(#[trigger] bytes[i] == 0 || bytes[i] == 92));
    let normal = forall|i: int| 0 <= i < components@.len() ==> (#[trigger] components@[i]) is Normal;
    &&& (allowed ==> exact && envelope)
    &&& (allowed ==> normal)
    &&& (exact && envelope && normal ==> allowed)
}

pub open spec fn descriptor_removal_plan_rule(
    mode: u32, type_mask: u32, directory_type: u32, recursive: bool, depth: usize, plan: RemovalKind,
) -> bool {
    let dir = mode & type_mask == directory_type;
    &&& ((plan is Leaf) <==> !dir)
    &&& ((plan is Directory) <==> (dir && !recursive))
    &&& (plan is Descend ==> recursive)
    &&& (plan is Descend && recursive ==> dir && depth < usize::MAX)
    &&& (dir && recursive && depth < usize::MAX ==> plan is Descend)
    &&& ((plan is Exhausted) <==> (dir && recursive && depth == usize::MAX))
    &&& (match plan { RemovalKind::Descend(next) => next as int == (depth as int) + 1, _ => true })
}

pub open spec fn descriptor_device_inode_rule(
    initial_device: u64, initial_inode: u64, current_device: u64, current_inode: u64, matched: bool,
) -> bool {
    &&& (matched ==> initial_device == current_device)
    &&& (matched ==> initial_inode == current_inode)
    &&& (initial_device == current_device && initial_inode == current_inode ==> matched)
}


pub open spec fn descriptor_removal_start_rule(
    recursive: bool, limit: usize, start: DescriptorRemovalStart,
) -> bool {
    start.removing && start.recursive == recursive && start.remaining == limit && start.depth == 0
}

pub open spec fn descriptor_rename_source_rule(
    mode: u32, links: u64, mask: u32, regular: u32, allowed: bool,
) -> bool {
    allowed == (links == 1 && mode & mask == regular)
}

pub open spec fn descriptor_open_flags_rule(
    requested: i32, no_follow: i32, close_on_exec: i32, nonblocking: i32, flags: i32,
) -> bool {
    flags == requested | (no_follow | close_on_exec | nonblocking)
}

pub open spec fn descriptor_open_result_rule(raw: i32, opened: Option<i32>) -> bool {
    match opened {
        Some(fd) => 0 <= raw && fd == raw,
        None => raw < 0,
    }
}

pub open spec fn descriptor_directory_read_rule(errno: i32, failure: Option<i32>) -> bool {
    match failure {
        None => errno == 0,
        Some(code) => errno != 0 && code == errno,
    }
}

pub open spec fn descriptor_effect_result_rule(status: i64, success: bool) -> bool {
    success == (status == 0)
}

pub open spec fn descriptor_rename_collision_rule(
    errno: Option<i32>, already_exists: i32, nonempty: i32, collision: bool,
) -> bool {
    collision == (match errno {
        Some(code) => code == already_exists || code == nonempty,
        None => false,
    })
}

pub open spec fn descriptor_unlink_flags_rule(
    directory: bool, remove_directory: i32, flags: i32,
) -> bool {
    if directory { flags == remove_directory } else { flags == 0 }
}

pub open spec fn descriptor_entry_visible_rule(name: Seq<u8>, visible: bool) -> bool {
    let reserved = (name.len() == 1 && name[0] == 46)
        || (name.len() == 2 && name[0] == 46 && name[1] == 46);
    visible != reserved
}

pub open spec fn descriptor_listing_count_rule(count: usize, limit: usize, allowed: bool) -> bool {
    allowed == (count <= limit)
}

pub open spec fn descriptor_component_rule(bytes: Seq<u8>, allowed: bool) -> bool {
    let reserved = (bytes.len() == 1 && bytes[0] == 46)
        || (bytes.len() == 2 && bytes[0] == 46 && bytes[1] == 46);
    allowed == (bytes.len() > 0 && !reserved && forall |i: int| 0 <= i < bytes.len()
        ==> #[trigger] bytes[i] != 0 && bytes[i] != 47 && bytes[i] != 92)
}


pub open spec fn descriptor_home_rule(
    home: &[PathPart<'_>], fixture: bool, root: DescriptorHome,
) -> bool {
    let canonical = seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")];
    let persistent = home@.len() == 3 && path_window(home@, 0, canonical, 0, 3);
    &&& ((root is Persistent) <==> persistent)
    &&& ((root is Fixture) <==> (!persistent && fixture))
    &&& ((root is Refused) <==> (!persistent && !fixture))
}

pub open spec fn descriptor_descent_rule(path: Seq<u8>, create: bool, result: Option<bool>) -> bool {
    match result {
        None => path.len() == 0,
        Some(make) => path.len() > 0 && make == create,
    }
}

pub open spec fn descriptor_mkdir_existing_rule(
    errno: Option<i32>, already_exists: i32, exists: bool,
) -> bool {
    exists == (errno == Some(already_exists))
}

pub open spec fn descriptor_staging_policy_rule(
    original_mode: u32, parent_mode: u32, owner: u32, effective_owner: u32, allowed: bool,
) -> bool {
    allowed == (owner == effective_owner && original_mode & 0o022 == 0 && parent_mode & 0o022 == 0)
}

pub open spec fn descriptor_restore_mode_rule(stage: u32, original: u32, mode: Option<u32>) -> bool {
    let private = stage & 0o7777 & !0o600u32 == 0;
    match mode {
        None => !private,
        Some(access) => private && access == original & 0o777,
    }
}

pub open spec fn descriptor_publish_mode_rule(stage: u32, original: u32, allowed: bool) -> bool {
    allowed == (stage & 0o7777 == original & 0o777)
}

pub open spec fn descriptor_stage_owner_rule(
    observed: (u32, u32), retained: (u32, u32), allowed: bool,
) -> bool {
    allowed == (observed == retained)
}

pub open spec fn descriptor_file_version_rule(
    observed: Seq<u8>, retained: Seq<u8>, matched: bool,
) -> bool {
    matched == (observed == retained)
}

pub open spec fn descriptor_file_size_rule(size: u64, limit: u64, allowed: bool) -> bool {
    allowed == (size <= limit)
}

pub open spec fn descriptor_read_probe_rule(limit: u64, probe: u64) -> bool {
    probe as int == limit as int + 1
}


pub open spec fn agent_file_read_bound_rule(requested: u64, maximum: u64, allowed: bool) -> bool {
    allowed == (1 <= requested <= maximum)
}

pub open spec fn agent_file_write_intent_rule(
    directory: bool, bytes: usize, expected: Option<&[u8]>, intent: AgentFileWriteIntent,
) -> bool {
    &&& ((intent is File) <==> !directory)
    &&& ((intent is Directory) <==> (directory && bytes == 0 && expected is None))
    &&& ((intent is RefuseDirectoryContent) <==> (directory && (bytes != 0 || expected is Some)))
}

pub open spec fn agent_file_version_rule(
    current: Option<&[u8]>, desired: &[u8], expected: Option<&[u8]>, plan: AgentFileVersion,
) -> bool {
    match (current, expected) {
        (None, None) => plan is Write,
        (None, Some(_)) => plan is Changed,
        (Some(actual), None) =>
            ((plan is Replay) <==> actual@ == desired@)
                && ((plan is Occupied) <==> actual@ != desired@),
        (Some(actual), Some(expected)) => {
            &&& ((plan is Replay) <==> actual@ == desired@)
            &&& ((plan is Write) <==> (actual@ != desired@ && actual@ == expected@))
            &&& ((plan is Changed) <==> (actual@ != desired@ && actual@ != expected@))
        },
    }
}

pub open spec fn agent_file_publication_rule<T, U>(
    verified: Option<T>, previous: Option<(u32, U)>, plan: AgentFilePublication<T, U>,
) -> bool {
    match plan {
        AgentFilePublication::Verified(original) => verified == Some(original),
        AgentFilePublication::Replace(mode, observed) => verified is None && previous == Some((mode, observed)),
        AgentFilePublication::Create => verified is None && previous is None,
    }
}

pub open spec fn agent_file_staging_rule<T, U>(
    publication: &AgentFilePublication<T, U>, read_write: i32, write_only: i32, mode: u32,
    stage: (i32, u32),
) -> bool {
    &&& stage.0 == (if publication is Verified { read_write } else { write_only })
    &&& match publication {
        AgentFilePublication::Replace(previous, _) => stage.1 == previous & 0o777,
        _ => stage.1 == mode,
    }
}

pub open spec fn agent_file_entry_kind_rule(
    mode: u32, mask: u32, directory: u32, regular: u32, symlink: u32, kind: AgentFileEntryKind,
) -> bool {
    let bits = mode & mask;
    &&& ((kind is Directory) <==> bits == directory)
    &&& ((kind is Regular) <==> (bits == regular && bits != directory))
    &&& ((kind is Symlink) <==> (bits == symlink && bits != directory && bits != regular))
    &&& ((kind is Other) <==> (bits != directory && bits != regular && bits != symlink))
}

pub open spec fn agent_file_hidden_rule(name: Seq<u8>, hidden: bool) -> bool {
    hidden == (name.len() > 0 && name[0] == 46)
}

pub open spec fn agent_file_entry_size_rule(native: i64, size: u64) -> bool {
    size as int == if native >= 0 { native as int } else { 0 }
}

pub open spec fn agent_file_error_rule(
    kind: AgentFileErrorKind, errno: Option<i32>, symlink_loop: i32, not_directory: i32, result: AgentFileError,
) -> bool {
    let traversal = errno == Some(symlink_loop) || errno == Some(not_directory);
    &&& ((result is Missing) <==> (kind is Missing))
    &&& ((result is Denied) <==> (kind is Denied))
    &&& ((result is Traversal) <==> (kind is Other && traversal))
    &&& ((result is Unavailable) <==> (kind is Other && !traversal))
}

pub open spec fn agent_file_cleanup_error_rule(code: Seq<u8>, log: bool) -> bool {
    log == (code != b"file_not_found"@)
}


pub open spec fn agent_file_identity_rule(
    requested: Option<(&[u8], u64)>, sandbox: &[u8], generation: u64, accepted: bool,
) -> bool {
    accepted == match requested {
        None => false,
        Some((owner, observed)) => owner@ == sandbox@ && observed == generation,
    }
}

pub open spec fn agent_home_parent_rule<E>(
    observation: Result<AgentFileEntryKind, (HomeIoKind, E)>, parent: HomeParent<E>,
) -> bool {
    match observation {
        Ok(kind) => (parent is Directory && kind is Directory) || (parent is WrongType && !(kind is Directory)),
        Err((kind, error)) => {
            if kind is Missing { parent is Missing } else { parent == HomeParent::Unavailable(error) }
        },
    }
}

pub open spec fn agent_home_presence_rule<E>(
    observation: Result<(), (HomeIoKind, E)>, presence: Result<bool, E>,
) -> bool {
    match observation {
        Ok(()) => presence == Ok(true),
        Err((kind, error)) => {
            if kind is Missing { presence == Ok(false) } else { presence == Err(error) }
        },
    }
}

pub open spec fn agent_home_collision_rule(kind: HomeIoKind, collision: bool) -> bool {
    collision <==> kind is Occupied
}

pub open spec fn agent_home_plan_count_rule(
    files: usize, links: usize, skills: usize, max_entries: usize, max_skills: usize,
    count: HomePlanCount,
) -> bool {
    let total = files as int + links as int + skills as int;
    &&& ((count is Overflow) <==> total > usize::MAX)
    &&& ((count is Allowed) <==> (total <= usize::MAX && total <= max_entries && skills <= max_skills))
}

pub open spec fn agent_home_file_bytes_rule(
    total: usize, bytes: usize, maximum: usize, next: HomeFileBytes,
) -> bool {
    let sum = total as int + bytes as int;
    &&& ((next is Oversize) <==> bytes > maximum)
    &&& ((next is Overflow) <==> (bytes <= maximum && sum > usize::MAX))
    &&& match next {
        HomeFileBytes::Total(value) => value as int == sum,
        _ => true,
    }
}

pub open spec fn agent_home_total_bytes_rule(total: usize, maximum: usize, allowed: bool) -> bool {
    allowed <==> total <= maximum
}

pub open spec fn agent_home_probe_target_rule(adopting: bool, probe: bool) -> bool {
    probe <==> !adopting
}

pub open spec fn agent_home_stage_suffix_rule(attempt: u32, suffix: Option<u32>) -> bool {
    &&& ((suffix is None) <==> attempt == 0)
    &&& (suffix is Some ==> suffix == Some(attempt))
}

pub open spec fn agent_home_entry_kind_rule(
    kind: HomePlannedKind, observed: AgentFileEntryKind, valid: bool,
) -> bool {
    valid <==> ((kind is Symlink && observed is Symlink)
        || (kind is File && observed is Regular)
        || (kind is Skill && observed is Directory))
}

pub open spec fn agent_home_plan_slot_rule<T>(previous: Option<T>, free: bool) -> bool {
    free <==> previous is None
}

pub open spec fn agent_home_link_text_rule(target: Seq<u8>, valid: bool) -> bool {
    valid <==> (target.len() > 0 && forall|i: int| 0 <= i < target.len() ==> (#[trigger] target[i]) != 0)
}

pub open spec fn agent_home_lexical_prefix_rule(path: Seq<PathPart<'_>>, root: Seq<PathPart<'_>>, inside: bool) -> bool {
    inside <==> path_window(path, 0, root, 0, root.len() as int)
}

pub open spec fn agent_home_template_entry_rule(
    symlink: bool, directory: bool, file: bool, action: HomeTemplateEntry,
) -> bool {
    &&& ((action is SkipSymlink) <==> symlink)
    &&& ((action is Traverse) <==> (!symlink && directory))
    &&& ((action is Copy) <==> (!symlink && !directory && file))
}

pub open spec fn agent_home_template_hardlink_rule(
    first: Option<PathPart<'_>>, name: Option<&[u8]>, allowed: bool,
) -> bool {
    allowed <==> match (first, name) {
        (Some(PathPart::Normal(component)), Some(name)) =>
            component@ == b"skills"@
            && !crate::enforcement::matches_at(name@, b".db"@, name@.len() - 3)
            && (forall|i: int| 0 <= i < name@.len() ==>
                !#[trigger] crate::enforcement::matches_at(name@, b".sqlite"@, i)),
        _ => false,
    }
}

pub open spec fn agent_home_template_worker_rule<E, P>(
    previous: Option<HomeTemplateFailure<E>>, joined: Result<Result<(), E>, P>,
    failure: Option<HomeTemplateFailure<E>>,
) -> bool {
    &&& (previous is Some ==> failure == previous)
    &&& (previous is None ==> match joined {
        Ok(Ok(())) => failure is None,
        Ok(Err(error)) => failure == Some(HomeTemplateFailure::Copy(error)),
        Err(_) => failure == Some(HomeTemplateFailure::Panic),
    })
}

pub open spec fn agent_home_lexical_pop_rule(last: Option<PathPart<'_>>, pop: bool) -> bool {
    pop <==> (last matches Some(part) && !(part is Prefix) && !(part is Root))
}

pub open spec fn agent_home_verify_in_stage_rule(skills: usize, verify: bool) -> bool {
    verify <==> skills == 0
}

pub open spec fn agent_home_template_chunk_rule(entries: usize, chunk: Option<usize>) -> bool {
    let workers = if entries < 4 { entries as int } else { 4 };
    &&& ((chunk is None) <==> entries <= 1)
    &&& (chunk matches Some(size) ==> (size > 0
        && (size as int - 1) * workers < entries
        && entries <= size as int * workers))
}

pub open spec fn agent_home_template_ready_rule<T>(value: T, ready: bool, reused: Option<T>) -> bool {
    &&& ((reused is Some) <==> ready)
    &&& (reused is Some ==> reused == Some(value))
}

pub open spec fn agent_home_template_publish_rule<E>(
    outcome: Result<(), (E, bool)>, cleanup: Result<bool, E>,
) -> bool {
    match outcome {
        Ok(()) => cleanup == Ok(false),
        Err((error, ready)) => if ready { cleanup == Ok(true) } else { cleanup == Err(error) },
    }
}

pub open spec fn checkpoint_capture_room_rule(buffered: u64, incoming: u64, limit: u64, fits: bool) -> bool {
    fits <==> (limit == u64::MAX || buffered as int + incoming as int <= limit as int)
}

pub open spec fn checkpoint_capture_source_rule(
    kind: AgentFileEntryKind, size: u64, retained: u64, current: bool,
) -> bool {
    current <==> (kind is Regular && size == retained)
}

pub open spec fn checkpoint_capture_copy_rule(
    captured: u64, retained: u64, digest: &[u8], expected: Option<&[u8]>, matched: bool,
) -> bool {
    matched <==> (captured == retained && (expected matches Some(value) && digest@ == value@))
}

pub open spec fn checkpoint_capture_temporary_rule(directory: bool, removal: CheckpointTemporaryRemoval) -> bool {
    directory <==> removal is Directory
}

pub open spec fn checkpoint_capture_eof_rule(bytes: usize, eof: bool) -> bool {
    eof <==> bytes == 0
}

pub open spec fn checkpoint_capture_written_rule(buffered: u64, written: u64, next: Option<u64>) -> bool {
    let total = buffered as int + written as int;
    &&& ((next is None) <==> total > u64::MAX)
    &&& (next matches Some(value) ==> value as int == total)
}

pub open spec fn checkpoint_capture_timestamp_rule(nanos: Option<u128>, stamp: u128) -> bool {
    stamp == match nanos {
        Some(value) => value,
        None => 0,
    }
}

pub open spec fn checkpoint_capture_path_equal_rule(
    left: Seq<PathPart<'_>>, right: Seq<PathPart<'_>>, same: bool,
) -> bool {
    same <==> (left.len() == right.len() && path_window(left, 0, right, 0, left.len() as int))
}


pub open spec fn repository_commit_text_rule(value: Seq<u8>, valid: bool) -> bool {
    valid <==> ((value.len() == 40 || value.len() == 64)
        && forall|i: int| 0 <= i < value.len() ==> crate::enforcement::lower_hex_digit(#[trigger] value[i]))
}

pub open spec fn repository_retained_bytes_rule(retained: Option<&[u8]>, observed: Seq<u8>, matched: bool) -> bool {
    matched <==> (retained is None || (retained matches Some(value) && value@ == observed))
}

pub open spec fn repository_public_admission_rule(
    connection: bool, retained: Option<&[u8]>, commit: Seq<u8>, admission: RepositoryPublicAdmission,
) -> bool {
    let matched = retained is None || (retained matches Some(value) && value@ == commit);
    &&& ((admission is SelectedConnection) <==> connection)
    &&& ((admission is Allowed) <==> (!connection && matched))
}

pub open spec fn repository_selected_binding_rule(
    selected: bool, requested: Option<&[u8]>, resolved: Seq<u8>, allowed: bool,
) -> bool {
    allowed <==> (!selected || (requested matches Some(value) && value@ == resolved))
}

pub open spec fn repository_http_read_rule(status: u16, public: bool, result: RepositoryHttpRead) -> bool {
    &&& ((result is Read) <==> (if public { status == 200 } else { 200 <= status <= 299 }))
    &&& ((result is PublicGone) <==> (public && (status == 401 || status == 403 || status == 404 || status == 410)))
    &&& ((result is Connection) <==> (!public && (status == 401 || status == 403)))
    &&& ((result is Missing) <==> (!public && (status == 404 || status == 409 || status == 422)))
}

pub open spec fn repository_archive_mode_rule(mode: u32, allowed: bool) -> bool {
    let kind = mode & 0o170000;
    allowed <==> (kind == 0 || kind == 0o040000 || kind == 0o100000 || kind == 0o120000)
}

pub open spec fn repository_archive_default_mode_rule(mode: Option<u32>, directory: bool, result: u32) -> bool {
    &&& (mode matches Some(value) ==> result == value)
    &&& (mode is None ==> result == if directory { 0o040755u32 } else { 0o100644u32 })
}

pub open spec fn repository_archive_link_rule(mode: u32, link: bool) -> bool {
    link <==> mode & 0o170000 == 0o120000
}

pub open spec fn repository_archive_permissions_rule(mode: u32, result: u32) -> bool {
    result == if mode & 0o111 == 0 { 0o644u32 } else { 0o755u32 }
}

pub open spec fn repository_source_pin_rule(kind: AgentFileEntryKind, bytes: u64, valid: bool) -> bool {
    valid <==> (kind is Regular && bytes <= 64)
}


pub open spec fn repository_git_component_rule(component: Seq<u8>, protected: bool) -> bool {
    protected <==> (component.len() == 4 && component[0] == b'.'
        && (component[1] == b'g' || component[1] == b'G')
        && (component[2] == b'i' || component[2] == b'I')
        && (component[3] == b't' || component[3] == b'T'))
}

pub open spec fn repository_archive_path_rule(
    relative: Seq<u8>, directory: bool, result: RepositoryArchivePath,
) -> bool {
    &&& ((result is Root) <==> (relative.len() == 0 && directory))
    &&& ((result is InvalidRoot) <==> (relative.len() == 0 && !directory))
    &&& ((result is SourcePin) <==> (relative.len() != 0 && relative == b".cma-source-pin"@))
    &&& ((result is Submodules) <==> (relative.len() != 0 && relative != b".cma-source-pin"@ && relative == b".gitmodules"@))
}

pub open spec fn repository_archive_extent_rule(decoded: u64, expected: u64, matched: bool) -> bool {
    matched <==> decoded == expected
}

pub open spec fn repository_reference_rule(
    requested: Option<&str>, fallback: Option<&str>, selected: Option<&str>,
) -> bool {
    selected == match requested {
        Some(value) => Some(value),
        None => match fallback {
            Some(value) if value@.len() > 0 => Some(value),
            _ => None,
        },
    }
}


pub open spec fn repository_archive_placement_rule(
    ancestors: Seq<Option<bool>>, mode: u32, directory: bool, placement: RepositoryArchivePlacement,
) -> bool {
    let shadowed = exists|i: int| 0 <= i < ancestors.len() && (#[trigger] ancestors[i]) == Some(false);
    &&& ((placement is Shadowed) <==> shadowed)
    &&& ((placement is DirectoryLink) <==> (!shadowed && directory && mode & 0o170000 == 0o120000))
}

pub open spec fn workspace_removal_location_rule(
    observed: Option<&[u8]>, expected: Seq<u8>, position: usize, location: WorkspaceLocation,
) -> bool {
    let equal = observed matches Some(identity) && identity@ == expected;
    &&& ((location is Absent) <==> observed is None)
    &&& ((location is Original) <==> equal)
    &&& ((location is Successor) <==> (observed is Some && !equal && position == 0))
}

pub open spec fn workspace_removal_ambiguous_rule<T>(existing: Option<T>, ambiguous: bool) -> bool {
    ambiguous <==> existing is Some
}

pub open spec fn workspace_removal_identity_rule(expected: u64, actual: u64, matched: bool) -> bool {
    matched <==> expected == actual
}

pub open spec fn workspace_removal_marker_rule(kind: AgentFileEntryKind, bytes: u64, allowed: bool) -> bool {
    allowed <==> (kind is Regular && bytes <= 64)
}

pub open spec fn workspace_removal_component_rule(part: PathPart<'_>, allowed: bool) -> bool {
    allowed <==> part is Normal
}

pub open spec fn workspace_removal_prefix_rule(
    held: bool, workspace: Option<&str>, prefix: WorkspaceTrashPrefix<'_>,
) -> bool {
    &&& ((prefix is Held) <==> held)
    &&& ((prefix is Legacy) <==> (!held && workspace is None))
    &&& (prefix matches WorkspaceTrashPrefix::Workspace(id) ==> workspace == Some(id))
}

pub open spec fn workspace_removal_record_source_rule<T>(
    historical: bool, saved: Option<T>, live: T, source: Option<T>,
) -> bool {
    &&& (saved is Some ==> source == saved)
    &&& (saved is None && historical ==> source is None)
    &&& (saved is None && !historical ==> source == Some(live))
}

pub open spec fn workspace_removal_source_rule(
    historical: bool, source: Seq<PathPart<'_>>, published: Seq<PathPart<'_>>,
    preparing: Seq<PathPart<'_>>, removing: Seq<PathPart<'_>>, allowed: bool,
) -> bool {
    allowed <==> (checkpoint_capture_path_equal_rule(source, published, true)
        || (historical && (checkpoint_capture_path_equal_rule(source, preparing, true)
            || checkpoint_capture_path_equal_rule(source, removing, true))))
}

pub open spec fn workspace_removal_artifact_rule(kind: AgentFileEntryKind, read: Option<bool>) -> bool {
    &&& ((read == Some(true)) <==> kind is Directory)
    &&& ((read == Some(false)) <==> kind is Regular)
    &&& ((read is None) <==> (!(kind is Directory) && !(kind is Regular)))
}

pub open spec fn workspace_removal_digest_rule(length: usize, qualified: bool) -> bool {
    qualified <==> length == 64
}

pub open spec fn workspace_removal_live_rule<T>(presence: Presence, name: T, source: Option<T>) -> bool {
    &&& ((source is Some) <==> presence is Original)
    &&& (source is Some ==> source == Some(name))
}

pub open spec fn workspace_removal_inspection_rule(historical: bool, all_locations: bool) -> bool {
    all_locations <==> historical
}

pub open spec fn workspace_removal_parent_rule<E>(parent: HomeParent<E>, allowed: bool) -> bool {
    allowed <==> parent is Directory
}

pub open spec fn workspace_removal_directory_rule(kind: AgentFileEntryKind, allowed: bool) -> bool {
    allowed <==> kind is Directory
}

pub open spec fn workspace_removal_trash_name_rule(name: Seq<u8>, route: WorkspaceTrashName) -> bool {
    let qualified = crate::enforcement::matches_at(name, seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'], 0)
        && name.len() >= 75 && name[74] == b'-'
        && forall|i: int| 10 <= i < 74 ==> (#[trigger] name[i]) != b'-';
    &&& ((route is Workspace) <==> qualified)
    &&& ((route is Artifact) <==> crate::enforcement::matches_at(name, seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'], 0))
    &&& (route matches WorkspaceTrashName::Workspace { digest_start, digest_end, operation_start }
        ==> digest_start == 10 && digest_end == 74 && operation_start == 75)
    &&& (route matches WorkspaceTrashName::Artifact { operation_start } ==> operation_start == 10)
}

pub open spec fn workspace_trash_owned_rule(
    kind: AgentFileEntryKind, expected_device: u64, expected_inode: u64,
    observed_device: u64, observed_inode: u64, matched: bool,
) -> bool {
    matched <==> (kind is Directory && expected_device == observed_device && expected_inode == observed_inode)
}

pub open spec fn workspace_trash_identity_probe_rule(count: usize, probe: bool) -> bool {
    probe <==> count == 1
}

pub open spec fn workspace_trash_record_rule(
    operation: Seq<u8>, workspace: Seq<u8>, name: Seq<u8>,
    saved_operation: Seq<u8>, saved_workspace: Seq<u8>, saved_name: Seq<u8>, matched: bool,
) -> bool {
    matched <==> (operation == saved_operation && workspace == saved_workspace && name == saved_name)
}

pub open spec fn workspace_trash_successor_rule(historical: bool, presence: Presence, refuse: bool) -> bool {
    refuse <==> historical && presence is Successor
}

pub open spec fn workspace_trash_release_rule(presence: Presence, source: bool) -> bool {
    source <==> !(presence is Original)
}

pub open spec fn workspace_trash_record_prefix_rule(historical: bool, prefix: &str) -> bool {
    &&& (historical ==> prefix == "historical-")
    &&& (!historical ==> prefix == "")
}

pub open spec fn workspace_trash_move_rule<T, E>(
    current: Result<T, (HomeIoKind, E)>, action: Result<Option<T>, E>,
) -> bool {
    match current {
        Ok(input) => action == Ok(Some(input)),
        Err((kind, error)) => if kind is Missing { action == Ok(None) } else { action == Err(error) },
    }
}


pub open spec fn workspace_trash_relative_rule(parts: Seq<PathPart<'_>>, allowed: bool) -> bool {
    let under_trash = parts.len() > 0 && (parts[0] matches PathPart::Normal(bytes) && bytes@ == b".trash"@);
    allowed <==> !under_trash
}

pub open spec fn workspace_trash_mismatch_rule(code: Seq<u8>, mismatch: bool) -> bool {
    mismatch <==> code == b"workspace_incarnation_mismatch"@
}

pub open spec fn workspace_trash_after_rename_rule(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    workspace_id: Option<&str>, checkout: Option<(AgentFileEntryKind, u64, u64)>,
    action: WorkspaceTrashAfterRename,
) -> bool {
    let owned = kind is Directory && device == current_device && inode == current_inode;
    let verified = workspace_id is None || (checkout matches Some((observed, dev, ino))
        && observed is Directory && dev == device && ino == inode);
    &&& ((action is Preserve) <==> (owned && verified))
    &&& ((action is Refuse) <==> !owned)
    &&& ((action is Restore) <==> (owned && !verified))
}

pub open spec fn workspace_trash_authorization_rule(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    path: Seq<PathPart<'_>>, reclaiming: Seq<PathPart<'_>>, probe: bool,
) -> bool {
    probe <==> (kind is Directory && device == current_device && inode == current_inode
        && checkpoint_capture_path_equal_rule(path, reclaiming, true))
}


pub open spec fn workspace_trash_release_order_rule<T>(held: T, legacy: T, paths: Seq<T>) -> bool {
    paths == seq![held, legacy]
}

pub open spec fn workspace_trash_replay_order_rule<T>(
    ready: T, reclaiming: T, legacy: Option<T>, paths: Seq<Option<T>>,
) -> bool {
    paths == seq![Some(ready), Some(reclaiming), legacy]
}

pub open spec fn workspace_trash_resume_rule(isolated: bool, resume: bool) -> bool {
    resume <==> !isolated
}

pub open spec fn workspace_unpublished_rule<E>(observed: Result<Presence, E>, absent: bool) -> bool {
    absent <==> (observed matches Ok(presence) && (presence is Absent || presence is Successor))
}

pub open spec fn workspace_checkpoint_inode_rule(
    checkpoint: Option<(u64, u64)>, inode: u64, binding: Result<Option<u64>, ()>,
) -> bool {
    match checkpoint {
        None => binding == Ok(None),
        Some((device, retained)) if retained == inode => binding == Ok(Some(device)),
        Some(_) => binding == Err(()),
    }
}

pub open spec fn workspace_staged_source_rule(
    observed: Option<&[u8]>, saved: Option<&[u8]>, same: bool,
) -> bool {
    same <==> ((observed is None && saved is None)
        || (observed matches Some(actual) && saved matches Some(retained) && actual@ == retained@))
}


pub open spec fn workspace_staging_publication_rule(
    phase: WorkspaceStagingPhase, plan: WorkspaceStagingPublication,
) -> bool {
    &&& ((plan is Refuse) <==> phase is Cloned)
    &&& ((plan is FinishSetup) <==> phase is SetupDone)
}


pub open spec fn workspace_staging_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f' || b'A' <= byte <= b'F'
}

pub open spec fn workspace_staging_commit_rule(value: Seq<u8>, valid: bool) -> bool {
    valid <==> ((value.len() == 40 || value.len() == 64)
        && forall|i: int| 0 <= i < value.len() ==> workspace_staging_hex(#[trigger] value[i]))
}

pub open spec fn workspace_receipt_at(command: WorkspaceStagingCommand<'_>, index: int) -> bool {
    &&& command.index == index
    &&& command.exit_code == 0
    &&& command.stdout@.len() == 64
    &&& command.stderr@.len() == 64
    &&& (forall|i: int| 0 <= i < 64 ==> workspace_staging_hex(#[trigger] command.stdout@[i]))
    &&& (forall|i: int| 0 <= i < 64 ==> workspace_staging_hex(#[trigger] command.stderr@[i]))
}

pub open spec fn workspace_staging_phase_rule(
    phase: WorkspaceStagingPhase, running: bool, total: usize, commands: Seq<WorkspaceStagingCommand<'_>>, allowed: bool,
) -> bool {
    if phase is Cloned {
        allowed <==> commands.len() == 0
    } else {
        allowed <==> (!running && commands.len() == total
            && forall|i: int| 0 <= i < commands.len() ==> workspace_receipt_at(#[trigger] commands[i], i))
    }
}

pub open spec fn workspace_staging_clear_rule<E>(
    observed: Option<Result<AgentFileEntryKind, (HomeIoKind, E)>>,
    plan: Result<Option<bool>, Option<E>>,
) -> bool {
    match observed {
        None => plan == Err(None),
        Some(Ok(kind)) => plan == Ok(Some(kind is Directory)),
        Some(Err((kind, error))) => if kind is Missing { plan == Ok(None) } else { plan == Err(Some(error)) },
    }
}

pub open spec fn git_inherited_key_rule(name: Seq<u8>, retain: bool) -> bool {
    retain <==> (name.len() < 4 || name[0] != b'G'
        || name[1] != b'I' || name[2] != b'T' || name[3] != b'_')
}

pub open spec fn git_source_config_rule(
    local: bool, config: (&str, Option<(&str, &str)>),
) -> bool {
    &&& ((config.0 == "3") <==> local)
    &&& ((config.1 == Some(("protocol.file.allow", "always"))) <==> local)
    &&& (!local ==> config == ("2", None))
}

pub open spec fn git_retained_directory_rule<E>(observed: Result<bool, E>, present: bool) -> bool {
    present <==> observed == Ok(true)
}

pub open spec fn git_deadline_rule(checkout: bool, seconds: u64) -> bool {
    &&& (checkout ==> seconds == 600)
    &&& (!checkout ==> seconds == 120)
}

pub open spec fn git_output_chunk_rule(current: usize, read: usize, retain: Option<usize>) -> bool {
    &&& ((retain is None) <==> read == 0)
    &&& (retain matches Some(bytes) ==> {
        let room = if current >= 65536 { 0 } else { 65536 - current as int };
        0 <= bytes <= read && bytes <= room && (bytes == read || bytes == room)
    })
}

pub open spec fn git_output_character_rule(character: char, clean: char) -> bool {
    let control = character as u32 <= 31 || 127 <= character as u32 <= 159;
    &&& (control ==> clean == ' ')
    &&& (!control ==> clean == character)
}

pub open spec fn git_session_started_rule(status: i32, started: bool) -> bool {
    started <==> status != -1
}

pub open spec fn git_session_group_rule(pid: Option<u32>, group: Option<i32>) -> bool {
    let target = pid matches Some(leader) && 0 < leader <= i32::MAX;
    &&& ((group is Some) <==> target)
    &&& (group matches Some(value) ==> (pid matches Some(leader) && value as int + leader as int == 0))
}

pub open spec fn git_exit_rule(success: bool, stderr: Seq<u8>, result: GitExit) -> bool {
    &&& ((result is Success) <==> success)
    &&& ((result is FailureWithDiagnostic) <==> (!success && stderr.len() != 0))
}

pub open spec fn git_output_operation_rule(join_failed: bool, operation: &str) -> bool {
    &&& (join_failed ==> operation == "join")
    &&& (!join_failed ==> operation == "read")
}

pub open spec fn git_loose_selector_rule(selector: Seq<u8>, route: GitLooseSelector) -> bool {
    let object = (selector.len() == 40 || selector.len() == 64)
        && forall|i: int| 0 <= i < selector.len() ==> crate::enforcement::lower_hex_digit(#[trigger] selector[i]);
    let head = selector == b"HEAD"@;
    let branch = crate::enforcement::matches_at(selector, b"refs/heads/"@, 0);
    &&& ((route is Object) <==> object)
    &&& ((route is Head) <==> (!object && head))
    &&& ((route is Branch) <==> (!object && !head && branch))
}

pub open spec fn git_symbolic_ref_rule(record: Seq<u8>, start: Option<usize>) -> bool {
    let valid = crate::enforcement::matches_at(record, b"ref: refs/"@, 0);
    &&& ((start is Some) <==> valid)
    &&& (start is Some ==> start == Some(5usize))
}

pub open spec fn git_loose_ref_limit_rule(count: usize) -> bool {
    count == 4
}

pub open spec fn git_ref_components_rule(parts: Seq<PathPart<'_>>, valid: bool) -> bool {
    valid <==> forall|i: int| 0 <= i < parts.len() ==> (#[trigger] parts[i]) is Normal
}

pub open spec fn git_loose_file_rule(regular: bool, size: u64, plan: Option<(u64, u64)>) -> bool {
    &&& ((plan is Some) <==> (regular && size <= 256))
    &&& (plan is Some ==> plan == Some((256u64, 257u64)))
}

pub open spec fn git_object_header_rule<E>(read: Result<(), E>, header: Seq<u8>, commit: bool) -> bool {
    commit <==> (read is Ok && header == b"commit "@)
}

pub open spec fn git_worktree_admin_rule(linked: Seq<u8>, start: Option<usize>) -> bool {
    let valid = crate::enforcement::matches_at(linked, b"gitdir: "@, 0);
    &&& ((start is Some) <==> valid)
    &&& (start is Some ==> start == Some(8usize))
}

pub open spec fn worktree_relative_names_rule<'a>(
    home: Seq<PathPart<'_>>, candidate: Seq<PathPart<'a>>, names: Option<(&'a [u8], &'a [u8])>,
) -> bool {
    let depth = home.len() as int;
    if candidate.len() != depth + 3
        || !path_window(candidate, 0, home, 0, depth)
    {
        names is None
    } else {
        match (candidate[depth], candidate[depth + 1], candidate[depth + 2]) {
            (PathPart::Normal(workspace), PathPart::Normal(parent), PathPart::Normal(worktree))
                if parent@ == b".worktrees"@ =>
            {
                names == Some((workspace, worktree))
            }
            _ => names is None,
        }
    }
}

pub open spec fn worktree_base_rule(staging: bool, base: Seq<u8>, route: WorktreeBase) -> bool {
    let resolved = (base.len() == 40 || base.len() == 64)
        && (forall|i: int| 0 <= i < base.len() ==> crate::enforcement::lower_hex_digit(#[trigger] base[i]));
    &&& ((route is ResolveAndCheckBranch) <==> !staging)
    &&& ((route is Resolved) <==> (staging && resolved))
}

pub open spec fn worktree_regular_file_rule<E>(
    observed: Result<AgentFileEntryKind, (HomeIoKind, E)>, present: Result<bool, E>,
) -> bool {
    match observed {
        Ok(kind) => present == Ok(kind is Regular),
        Err((kind, error)) => if kind is Missing { present == Ok(false) } else { present == Err(error) },
    }
}

pub open spec fn worktree_reservation_rule<T, E>(
    observed: Result<T, E>, route: WorktreeReservation<E>,
) -> bool {
    match observed {
        Ok(_) => route is Reserved,
        Err(error) => route == WorktreeReservation::InspectExisting(error),
    }
}

pub open spec fn worktree_retry_reference_rule<E>(
    reference: Result<bool, E>, reservation: E, result: Result<(), E>,
) -> bool {
    match reference {
        Ok(true) => result == Ok(()),
        Ok(false) => result == Err(reservation),
        Err(error) => result == Err(error),
    }
}

pub open spec fn worktree_checkout_rule<T, E>(
    staged: bool, observation: Result<T, E>, result: Result<T, (bool, E)>,
) -> bool {
    match observation {
        Ok(output) => result == Ok(output),
        Err(error) => result == Err((!staged, error)),
    }
}


pub open spec fn snapshot_export_arguments_rule(count: usize, accepted: bool) -> bool {
    accepted <==> count == 2
}

pub open spec fn snapshot_export_separate_rule(
    source: Seq<PathPart<'_>>, output: Seq<PathPart<'_>>, separate: bool,
) -> bool {
    separate <==> (!path_window(source, 0, output, 0, output.len() as int)
        && !path_window(output, 0, source, 0, source.len() as int))
}

pub open spec fn snapshot_export_mount_rule(role: SnapshotExportMount, read_only: bool, admitted: bool) -> bool {
    admitted <==> ((role is Source) == read_only)
}

pub open spec fn snapshot_export_source_rule(
    sandbox: Seq<u8>, generation: u64, requested_sandbox: Seq<u8>, requested_generation: u64,
    matches: bool,
) -> bool {
    matches <==> (sandbox == requested_sandbox && generation == requested_generation)
}

pub open spec fn snapshot_export_home_rule(actual: Option<&[u8]>, requested: Seq<u8>, matches: bool) -> bool {
    matches <==> (actual matches Some(identity) && identity@ == requested)
}

pub open spec fn snapshot_export_slot_rule(
    directory: bool, symlink: bool, count: usize, limit: usize, admitted: bool,
) -> bool {
    admitted <==> (directory && !symlink && count < limit)
}

pub open spec fn snapshot_export_open_rule<T, E>(
    observation: Result<T, (HomeIoKind, E)>, opened: Result<Option<T>, E>,
) -> bool {
    match observation {
        Ok(file) => opened == Ok(Some(file)),
        Err((kind, error)) => if kind is Missing { opened == Ok(None) } else { opened == Err(error) },
    }
}

pub open spec fn snapshot_export_link_rule<E>(
    observation: Result<(), (HomeIoKind, E)>, route: Result<Option<E>, E>,
) -> bool {
    match observation {
        Ok(()) => route == Ok(None),
        Err((kind, error)) => if kind is Occupied { route == Ok(Some(error)) } else { route == Err(error) },
    }
}

pub open spec fn snapshot_export_read_only_rule(flags: u64, read_only_bit: u64, read_only: bool) -> bool {
    read_only <==> flags & read_only_bit != 0
}

#[verifier::prophetic]
pub open spec fn snapshot_export_record_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    retained: Option<&'a T>, requested: &'a T, equal: F, action: SnapshotExportRecord,
) -> bool {
    match retained {
        None => action is Publish,
        Some(retained) => (equal.ensures((retained, requested), true) && action is Replay)
            || (equal.ensures((retained, requested), false) && action is Refuse),
    }
}

}
