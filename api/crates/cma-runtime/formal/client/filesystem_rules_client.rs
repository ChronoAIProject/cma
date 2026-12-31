use cma_runtime::filesystem_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_exact_path_part(left: PathPart<'_>, right: PathPart<'_>) {
    let matched = same_path_part(left, right);
    assert(matched && left is Normal ==> right is Normal); // checks exact_path_part_rule with filesystem_rules_client::check_exact_path_part in filesystem_rules::filesystem_components_keep_native_kind_and_bytes
    let root = same_path_part(PathPart::Root, PathPart::Root);
    let wrong = same_path_part(PathPart::Root, PathPart::Current);
    assert(root && !wrong);
}

pub fn check_path_component_window(left: &[PathPart<'_>], right: &[PathPart<'_>], count: usize) {
    let matched = path_components_equal(left, 0, right, 0, count);
    assert(matched ==> count <= left@.len()); // checks path_component_window_rule with filesystem_rules_client::check_path_component_window in filesystem_rules::filesystem_component_windows_keep_prefix_direction
    let empty = path_components_equal(&[], 0, &[], 0, 0);
    let beyond = path_components_equal(&[], 0, &[], 0, 1);
    assert(empty && !beyond);
}

pub fn check_runtime_root_coverage(
    home: &[PathPart<'_>], root: &[PathPart<'_>], requested: &[PathPart<'_>], removing: bool,
) {
    let private = covers_protected_runtime_root(home, root, requested, removing);
    assert(private ==> root@.len() >= home@.len() - 1); // checks runtime_root_coverage_rule with filesystem_rules_client::check_runtime_root_coverage in filesystem_rules::filesystem_root_exception_protects_descendants_and_removal_ancestors
    let protected = covers_protected_runtime_root(&[], &[], &[], false);
    let outside = covers_protected_runtime_root(&[PathPart::Root], &[], &[], true);
    assert(protected && !outside);
}

pub fn check_runtime_state_coverage(
    home: &[PathPart<'_>], state: &[PathPart<'_>], checkpoint: &[PathPart<'_>],
    request: &[PathPart<'_>], removing: bool,
) {
    let private = covers_private_runtime_paths(home, state, checkpoint, request, removing);
    let state_covered = covers_protected_runtime_root(home, state, request, removing);
    let checkpoint_covered = covers_protected_runtime_root(home, checkpoint, request, removing);
    assert(private ==> state_covered || checkpoint_covered); // checks runtime_state_coverage_rule with filesystem_rules_client::check_runtime_state_coverage in filesystem_rules::runtime_filesystem_scope_covers_state_and_checkpoint_independently
    assert(state_covered || checkpoint_covered ==> private);
    let protected = covers_private_runtime_paths(&[], &[], &[], &[], false);
    let outside = covers_private_runtime_paths(&[PathPart::Root], &[], &[], &[], true);
    assert(protected && !outside);
}

pub fn check_observed_relative_path(original: &str, converted: Option<&str>, parts: &[PathPart<'_>]) {
    let allowed = observed_relative_path_allowed(original, converted, parts);
    assert(allowed ==> (forall|i: int| 0 <= i < parts@.len() ==> (#[trigger] parts@[i]) is Normal)); // checks observed_relative_path_rule with filesystem_rules_client::check_observed_relative_path in filesystem_rules::relative_filesystem_path_requires_only_normal_components_and_exact_text
    assert(allowed ==> converted is Some && converted->Some_0@ == original@);
    let missing = observed_relative_path_allowed("good", None, &[]);
    assert(!missing);
}

pub fn check_descriptor_removal_plan(mode: u32, mask: u32, directory: u32, recursive: bool, depth: usize) {
    let plan = plan_descriptor_removal(mode, mask, directory, recursive, depth);
    assert(plan is Descend ==> recursive);
    if let RemovalKind::Descend(next) = plan {
        assert(next as int == depth as int + 1); // checks descriptor_removal_plan_rule with filesystem_rules_client::check_descriptor_removal_plan in filesystem_rules::descriptor_removal_distinguishes_files_recursion_and_depth
    }
    assert(0u32 & 1u32 == 0u32) by (bit_vector);
    assert(1u32 & 1u32 == 1u32) by (bit_vector);
    let leaf = plan_descriptor_removal(0, 1, 1, true, 64);
    let empty_dir = plan_descriptor_removal(1, 1, 1, false, 64);
    let descend = plan_descriptor_removal(1, 1, 1, true, 64);
    let exhausted = plan_descriptor_removal(1, 1, 1, true, usize::MAX);
    assert(leaf is Leaf);
    assert(empty_dir is Directory);
    assert(exhausted is Exhausted);
    assert(descend matches RemovalKind::Descend(next) && next == 65);
}

pub fn check_descriptor_identity(device: u64, inode: u64, current_device: u64, current_inode: u64) {
    let same = descriptor_identity_matches(device, inode, current_device, current_inode);
    assert(same ==> inode == current_inode); // checks descriptor_device_inode_rule with filesystem_rules_client::check_descriptor_identity in filesystem_rules::descriptor_unlink_refuses_both_device_and_inode_changes
    assert(same ==> device == current_device);
    let exact = descriptor_identity_matches(1, 2, 1, 2);
    let swapped = descriptor_identity_matches(1, 2, 1, 3);
    assert(exact && !swapped);
}


pub fn check_descriptor_removal_start(recursive: bool, limit: usize) {
    let plan = descriptor_removal_start(recursive, limit);
    assert(plan.removing && plan.recursive == recursive && plan.remaining == limit && plan.depth == 0); // checks descriptor_removal_start_rule with filesystem_rules_client::check_descriptor_removal_start in filesystem_rules::descriptor_removal_starts_in_destructive_scope_at_depth_zero
    let shallow = descriptor_removal_start(false, 10_000);
    let recursive = descriptor_removal_start(true, 0);
    assert(shallow.removing && !shallow.recursive && shallow.remaining == 10_000 && shallow.depth == 0);
    assert(recursive.removing && recursive.recursive && recursive.remaining == 0 && recursive.depth == 0);
}

pub fn check_descriptor_rename_source(mode: u32, links: u64, mask: u32, regular: u32) {
    let allowed = descriptor_rename_source(mode, links, mask, regular);
    assert(allowed ==> links == 1 && (mode & mask) == regular); // checks descriptor_rename_source_rule with filesystem_rules_client::check_descriptor_rename_source in filesystem_rules::descriptor_rename_source_requires_one_link_and_regular_kind
    assert(links == 1 && (mode & mask) == regular ==> allowed);
    assert(0o100600u32 & 0o170000u32 == 0o100000u32) by (bit_vector);
    assert(0o120600u32 & 0o170000u32 != 0o100000u32) by (bit_vector);
    let regular = descriptor_rename_source(0o100600, 1, 0o170000, 0o100000);
    let linked = descriptor_rename_source(0o100600, 2, 0o170000, 0o100000);
    let symlink = descriptor_rename_source(0o120600, 1, 0o170000, 0o100000);
    assert(regular && !linked && !symlink);
}

pub fn check_descriptor_open_flags(requested: i32, no_follow: i32, close_on_exec: i32, nonblocking: i32) {
    let flags = descriptor_open_flags(requested, no_follow, close_on_exec, nonblocking);
    assert(flags == requested | (no_follow | close_on_exec | nonblocking)); // checks descriptor_open_flags_rule with filesystem_rules_client::check_descriptor_open_flags in filesystem_rules::descriptor_open_retains_the_request_and_all_protections
    assert(flags & nonblocking == nonblocking) by (bit_vector)
        requires flags == requested | (no_follow | close_on_exec | nonblocking);
    assert(flags & requested == requested) by (bit_vector)
        requires flags == requested | (no_follow | close_on_exec | nonblocking);
    assert(1i32 | (2i32 | 4i32 | 8i32) == 15i32) by (bit_vector);
    assert(0i32 | (2i32 | 4i32 | 8i32) == 14i32) by (bit_vector);
    let extra = descriptor_open_flags(1, 2, 4, 8);
    let required = descriptor_open_flags(0, 2, 4, 8);
    assert(extra == 15 && required == 14);
}

pub fn check_descriptor_open_result(raw: i32) {
    let opened = descriptor_open_result(raw);
    assert(raw >= 0 ==> opened == Some(raw)); // checks descriptor_open_result_rule with filesystem_rules_client::check_descriptor_open_result in filesystem_rules::descriptor_open_transfers_zero_and_rejects_negative
    assert(raw < 0 ==> opened is None);
    let failed = descriptor_open_result(-1);
    let zero = descriptor_open_result(0);
    let last = descriptor_open_result(i32::MAX);
    assert(failed is None && zero == Some(0) && last == Some(i32::MAX));
}

pub fn check_descriptor_directory_read(errno: i32) {
    let failure = descriptor_directory_read_error(errno);
    assert(errno != 0 ==> failure == Some(errno)); // checks descriptor_directory_read_rule with filesystem_rules_client::check_descriptor_directory_read in filesystem_rules::descriptor_effect_status_is_exactly_zero
    assert(errno == 0 ==> failure is None);
    let eof = descriptor_directory_read_error(0);
    let io_error = descriptor_directory_read_error(5);
    assert(eof is None && io_error == Some(5));
}

pub fn check_descriptor_effect_result(status: i64) {
    let succeeded = descriptor_effect_succeeded(status);
    assert(succeeded ==> status == 0); // checks descriptor_effect_result_rule with filesystem_rules_client::check_descriptor_effect_result in filesystem_rules::descriptor_effect_status_is_exactly_zero
    assert(status == 0 ==> succeeded);
    let zero = descriptor_effect_succeeded(0);
    let positive = descriptor_effect_succeeded(1);
    let negative = descriptor_effect_succeeded(-1);
    assert(zero && !positive && !negative);
}

pub fn check_descriptor_rename_collision(errno: Option<i32>, already_exists: i32, nonempty: i32) {
    let collision = descriptor_rename_collision(errno, already_exists, nonempty);
    assert(collision ==> errno == Some(already_exists) || errno == Some(nonempty)); // checks descriptor_rename_collision_rule with filesystem_rules_client::check_descriptor_rename_collision in filesystem_rules::descriptor_collision_requires_either_native_errno
    assert((errno == Some(already_exists) || errno == Some(nonempty)) ==> collision);
    let already_exists = descriptor_rename_collision(Some(11), 11, 22);
    let nonempty = descriptor_rename_collision(Some(22), 11, 22);
    let denied = descriptor_rename_collision(Some(33), 11, 22);
    let absent = descriptor_rename_collision(None, 11, 22);
    assert(already_exists && nonempty && !denied && !absent);
}

pub fn check_descriptor_unlink_flags(directory: bool, remove_directory: i32) {
    let flags = descriptor_unlink_flags(directory, remove_directory);
    assert(!directory ==> flags == 0); // checks descriptor_unlink_flags_rule with filesystem_rules_client::check_descriptor_unlink_flags in filesystem_rules::descriptor_unlink_applies_the_directory_flag_only_to_directories
    assert(directory ==> flags == remove_directory);
    let leaf = descriptor_unlink_flags(false, 512);
    let dir = descriptor_unlink_flags(true, 512);
    assert(leaf == 0 && dir == 512);
}

pub fn check_descriptor_entry_visible(name: &[u8]) {
    let visible = descriptor_entry_visible(name);
    assert(name@.len() == 2 && name@[0] == b'.' && name@[1] == b'.' ==> !visible); // checks descriptor_entry_visible_rule with filesystem_rules_client::check_descriptor_entry_visible in filesystem_rules::descriptor_listing_excludes_only_dot_and_dot_dot
    assert(name@.len() == 1 && name@[0] == b'.' ==> !visible);
    assert(name@.len() > 2 ==> visible);
    let dot_name: &[u8] = &[b'.'];
    let parent_name: &[u8] = &[b'.', b'.'];
    let hidden_name: &[u8] = &[b'.', b'a'];
    assert(dot_name@ =~= seq![b'.']);
    assert(parent_name@ =~= seq![b'.', b'.']);
    assert(hidden_name@ =~= seq![b'.', b'a']);
    let dot = descriptor_entry_visible(dot_name);
    let parent = descriptor_entry_visible(parent_name);
    let hidden = descriptor_entry_visible(hidden_name);
    assert(!dot && !parent && hidden);
}

pub fn check_descriptor_listing_count(count: usize, limit: usize) {
    let allowed = descriptor_listing_count_allowed(count, limit);
    assert(count == limit ==> allowed); // checks descriptor_listing_count_rule with filesystem_rules_client::check_descriptor_listing_count in filesystem_rules::descriptor_listing_includes_the_limit_and_refuses_the_next_child
    assert(count < limit ==> allowed);
    assert(count > limit ==> !allowed);
    let last = descriptor_listing_count_allowed(10_000, 10_000);
    let first_over = descriptor_listing_count_allowed(10_001, 10_000);
    assert(last && !first_over);
}

pub fn check_descriptor_component(bytes: &[u8], index: usize) {
    let allowed = descriptor_component_allowed(bytes);
    assert(allowed && index < bytes@.len() ==> bytes@[index as int] != b'/' && bytes@[index as int] != b'\\' && bytes@[index as int] != 0); // checks descriptor_component_rule with filesystem_rules_client::check_descriptor_component in filesystem_rules::descriptor_component_rejects_reserved_and_nested_names
    assert(allowed ==> bytes@.len() > 0 && bytes@ != seq![b'.'] && bytes@ != seq![b'.', b'.']);
    let ordinary = descriptor_component_allowed(&[b'a']);
    let parent = descriptor_component_allowed(&[b'.', b'.']);
    let nested = descriptor_component_allowed(&[b'a', b'/', b'b']);
    let nul = descriptor_component_allowed(&[b'a', 0]);
    assert(ordinary && !parent && !nested && !nul);
}


pub fn check_descriptor_home(home: &[PathPart<'_>], fixture: bool) {
    let selected = descriptor_home(home, fixture);
    assert(selected is Fixture ==> fixture); // checks descriptor_home_rule with filesystem_rules_client::check_descriptor_home in filesystem_rules::descriptor_home_admits_only_the_retained_path_in_production
    assert(selected is Persistent ==> home@.len() == 3);
    assert(selected is Refused ==> !fixture);
    let production = descriptor_home(&[], false);
    let test = descriptor_home(&[], true);
    let parts: &[PathPart<'_>] = &[PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")];
    assert(parts@ =~= seq![PathPart::Root, PathPart::Normal(b"home"), PathPart::Normal(b"cma")]);
    assert(path_window(parts@, 0, parts@, 0, 3)) by {
        assert forall |i: int| 0 <= i < 3 implies path_part_matches(parts@[i], parts@[i]) by {
            if i == 0 {
                assert(parts@[i] is Root);
            } else if i == 1 {
                assert(parts@[i] == PathPart::Normal(b"home"));
            } else {
                assert(parts@[i] == PathPart::Normal(b"cma"));
            }
        };
    };
    let persistent = descriptor_home(parts, false);
    assert(production is Refused && test is Fixture && persistent is Persistent);
}

pub fn check_descriptor_descent(path: &[u8], create: bool) {
    let branch = descriptor_descent(path, create);
    assert(path@.len() > 0 ==> branch == Some(create)); // checks descriptor_descent_rule with filesystem_rules_client::check_descriptor_descent in filesystem_rules::descriptor_descent_keeps_the_original_creation_intent
    assert(path@.len() == 0 ==> branch is None);
    let empty = descriptor_descent(&[], true);
    let plain = descriptor_descent(&[b'a'], false);
    let create = descriptor_descent(&[b'a'], true);
    assert(empty is None && plain == Some(false) && create == Some(true));
}

pub fn check_descriptor_mkdir_existing(errno: Option<i32>, already_exists: i32) {
    let keep = descriptor_mkdir_existing(errno, already_exists);
    assert(keep ==> errno == Some(already_exists)); // checks descriptor_mkdir_existing_rule with filesystem_rules_client::check_descriptor_mkdir_existing in filesystem_rules::descriptor_mkdir_keeps_only_an_explicit_existing_entry
    assert(errno == Some(already_exists) ==> keep);
    let found = descriptor_mkdir_existing(Some(17), 17);
    let other = descriptor_mkdir_existing(Some(20), 17);
    let absent = descriptor_mkdir_existing(None, 17);
    assert(found && !other && !absent);
}

pub fn check_descriptor_staging_policy(original: u32, parent: u32, owner: u32, current: u32) {
    let admitted = descriptor_staging_policy(original, parent, owner, current);
    assert(admitted ==> owner == current && original & 0o022 == 0 && parent & 0o022 == 0); // checks descriptor_staging_policy_rule with filesystem_rules_client::check_descriptor_staging_policy in filesystem_rules::descriptor_staging_refuses_foreign_and_shared_writable_parents
    assert(owner == current && original & 0o022 == 0 && parent & 0o022 == 0 ==> admitted);
    assert(0o644u32 & 0o022u32 == 0u32) by (bit_vector);
    assert(0o755u32 & 0o022u32 == 0u32) by (bit_vector);
    assert(0o775u32 & 0o022u32 != 0u32) by (bit_vector);
    let secure = descriptor_staging_policy(0o644, 0o755, 10, 10);
    let shared = descriptor_staging_policy(0o644, 0o775, 10, 10);
    let foreign = descriptor_staging_policy(0o644, 0o755, 11, 10);
    assert(secure && !shared && !foreign);
}

pub fn check_descriptor_restore_mode(stage: u32, original: u32) {
    let selected = descriptor_restore_mode(stage, original);
    assert(selected is Some ==> stage & 0o7777 & !0o600u32 == 0 && selected == Some(original & 0o777)); // checks descriptor_restore_mode_rule with filesystem_rules_client::check_descriptor_restore_mode in filesystem_rules::descriptor_restore_mode_requires_a_private_stage
    assert(stage & 0o7777 & !0o600u32 != 0 ==> selected is None);
    assert(0o100600u32 & 0o7777u32 & !0o600u32 == 0u32) by (bit_vector);
    assert(0o100640u32 & 0o7777u32 & !0o600u32 != 0u32) by (bit_vector);
    assert(0o104751u32 & 0o777u32 == 0o751u32) by (bit_vector);
    let exact = descriptor_restore_mode(0o100600, 0o104751);
    let shared = descriptor_restore_mode(0o100640, 0o104751);
    assert(exact == Some(0o751) && shared is None);
}

pub fn check_descriptor_publish_mode(stage: u32, original: u32) {
    let allowed = descriptor_publish_mode(stage, original);
    assert(allowed ==> stage & 0o7777 == original & 0o777); // checks descriptor_publish_mode_rule with filesystem_rules_client::check_descriptor_publish_mode in filesystem_rules::descriptor_publish_mode_matches_the_ordinary_access_bits_exactly
    assert(stage & 0o7777 == original & 0o777 ==> allowed);
    assert(0o100751u32 & 0o7777u32 == 0o751u32) by (bit_vector);
    assert(0o104751u32 & 0o7777u32 != 0o751u32) by (bit_vector);
    assert(0o104751u32 & 0o777u32 == 0o751u32) by (bit_vector);
    let exact = descriptor_publish_mode(0o100751, 0o104751);
    let elevated = descriptor_publish_mode(0o104751, 0o104751);
    assert(exact && !elevated);
}

pub fn check_descriptor_stage_owner(observed: (u32, u32), retained: (u32, u32)) {
    let allowed = descriptor_stage_owner(observed, retained);
    assert(allowed ==> observed.0 == retained.0 && observed.1 == retained.1); // checks descriptor_stage_owner_rule with filesystem_rules_client::check_descriptor_stage_owner in filesystem_rules::descriptor_stage_owner_binds_both_ids
    assert(observed.0 == retained.0 && observed.1 == retained.1 ==> allowed);
    let exact = descriptor_stage_owner((2, 3), (2, 3));
    let other_group = descriptor_stage_owner((2, 4), (2, 3));
    let other_user = descriptor_stage_owner((4, 3), (2, 3));
    assert(exact && !other_group && !other_user);
}

pub fn check_descriptor_file_version(observed: &[u8], retained: &[u8]) {
    let matched = descriptor_file_version_matches(observed, retained);
    assert(matched ==> observed@.len() == retained@.len()); // checks descriptor_file_version_rule with filesystem_rules_client::check_descriptor_file_version in filesystem_rules::descriptor_version_rejects_changed_bytes_and_extensions
    assert(matched && observed@.len() > 0 ==> observed@[0] == retained@[0]);
    assert(observed@ == retained@ ==> matched);
    let first: &[u8] = &[b'a'];
    let other: &[u8] = &[b'b'];
    assert(first@ =~= seq![b'a']);
    assert(other@ =~= seq![b'b']);
    assert(first@[0] != other@[0]);
    let same = descriptor_file_version_matches(first, first);
    let extended = descriptor_file_version_matches(first, &[]);
    let different = descriptor_file_version_matches(first, other);
    assert(same && !extended && !different);
}

pub fn check_descriptor_file_size(size: u64, limit: u64) {
    let accepted = descriptor_file_size_allowed(size, limit);
    assert(size == limit ==> accepted); // checks descriptor_file_size_rule with filesystem_rules_client::check_descriptor_file_size in filesystem_rules::descriptor_file_size_includes_the_limit
    assert(size > limit ==> !accepted);
    let exact = descriptor_file_size_allowed(63, 63);
    let exceeded = descriptor_file_size_allowed(64, 63);
    assert(exact && !exceeded);
}

pub fn check_descriptor_read_probe(limit: u64)
    requires limit < u64::MAX,
{
    let probe = descriptor_read_probe(limit);
    assert(probe as int - limit as int == 1); // checks descriptor_read_probe_rule with filesystem_rules_client::check_descriptor_read_probe in filesystem_rules::descriptor_probe_reads_one_byte_above_the_limit
    let one = descriptor_read_probe(0);
    let last = descriptor_read_probe(u64::MAX - 1);
    assert(one == 1 && last == u64::MAX);
}


pub fn check_agent_file_read_bound(requested: u64, maximum: u64) {
    let allowed = agent_file_read_bound(requested, maximum);
    assert(allowed ==> requested > 0); // checks agent_file_read_bound_rule with filesystem_rules_client::check_agent_file_read_bound in filesystem_rules::agent_file_reads_require_positive_bounds
    assert(allowed == (requested != 0 && requested <= maximum));
    let zero = agent_file_read_bound(0, 8);
    let last = agent_file_read_bound(8, 8);
    let excess = agent_file_read_bound(9, 8);
    assert(!zero && last && !excess);
}

pub fn check_agent_file_write_intent(directory: bool, bytes: usize, expected: Option<&[u8]>) {
    let plan = agent_file_write_intent(directory, bytes, expected);
    assert(plan is Directory ==> expected is None); // checks agent_file_write_intent_rule with filesystem_rules_client::check_agent_file_write_intent in filesystem_rules::agent_file_directory_writes_reject_content_or_versions
    assert((plan is Directory) == (directory && bytes == 0 && expected is None));
    let file = agent_file_write_intent(false, 1, Some(&[]));
    let directory = agent_file_write_intent(true, 0, None);
    let versioned = agent_file_write_intent(true, 0, Some(&[]));
    let content = agent_file_write_intent(true, 1, None);
    assert(file is File && directory is Directory && versioned is RefuseDirectoryContent && content is RefuseDirectoryContent);
}

pub fn check_agent_file_version(current: &[u8], desired: &[u8], expected: Option<&[u8]>) {
    let plan = agent_file_version(Some(current), desired, expected);
    assert(current@ == desired@ ==> plan is Replay); // checks agent_file_version_rule with filesystem_rules_client::check_agent_file_version in filesystem_rules::agent_file_version_replay_precedes_expected_version
    assert(plan is Replay ==> current@ == desired@);
    assert(plan is Occupied ==> current@ != desired@ && expected is None);
    let current: &[u8] = &[7u8];
    let changed: &[u8] = &[8u8];
    assert(current@ =~= seq![7u8]);
    assert(changed@ =~= seq![8u8]);
    let replay = agent_file_version(Some(current), current, Some(changed));
    let replace = agent_file_version(Some(current), changed, Some(current));
    let occupied = agent_file_version(Some(current), changed, None);
    let stale = agent_file_version(None, changed, Some(current));
    let create = agent_file_version(None, changed, None);
    assert(replay is Replay && replace is Write && occupied is Occupied && stale is Changed && create is Write);
}

pub fn check_agent_file_publication(verified: Option<i32>, previous: Option<(u32, i32)>) {
    let selected = agent_file_publication(verified, previous);
    assert(verified is Some ==> selected is Verified); // checks agent_file_publication_rule with filesystem_rules_client::check_agent_file_publication in filesystem_rules::agent_file_publication_keeps_the_retained_handle_and_target
    match selected {
        AgentFilePublication::Verified(value) => assert(verified == Some(value)),
        AgentFilePublication::Replace(mode, target) => assert(previous == Some((mode, target))),
        AgentFilePublication::Create => assert(previous is None && verified is None),
    }
    let exact = agent_file_publication(Some(7), Some((8, 9)));
    assert(exact matches AgentFilePublication::Verified(value) && value == 7);
    let ordinary = agent_file_publication(None::<i32>, Some((8, 9)));
    assert(ordinary matches AgentFilePublication::Replace(mode, target) && mode == 8 && target == 9);
}

pub fn check_agent_file_staging(publication: &AgentFilePublication<i32, i32>, rw: i32, wo: i32, mode: u32) {
    let open = agent_file_staging(publication, rw, wo, mode);
    assert(publication is Verified ==> open.0 == rw); // checks agent_file_staging_rule with filesystem_rules_client::check_agent_file_staging in filesystem_rules::agent_file_staging_applies_native_access_and_ordinary_mode
    assert(!(publication is Verified) ==> open.0 == wo);
    assert(0o104755u32 & 0o777u32 == 0o755u32) by (bit_vector);
    let kept = agent_file_staging(&AgentFilePublication::Verified::<i32, i32>(6), 2, 1, 0o600);
    let replacing = agent_file_staging(&AgentFilePublication::Replace::<i32, i32>(0o104755, 7), 2, 1, 0o600);
    assert(kept == (2, 0o600) && replacing == (1, 0o755));
}

pub fn check_agent_file_entry_kind(mode: u32, mask: u32, directory: u32, regular: u32, symlink: u32) {
    let kind = agent_file_entry_kind(mode, mask, directory, regular, symlink);
    assert((kind is Symlink) ==> mode & mask == symlink); // checks agent_file_entry_kind_rule with filesystem_rules_client::check_agent_file_entry_kind in filesystem_rules::agent_file_listing_keeps_native_kind_and_hidden_name
    assert(mode & mask == directory ==> kind is Directory);
    assert(mode & mask == regular && mode & mask != directory ==> kind is Regular);
    assert((0o120777u32 & 0o170000u32) == 0o120000u32) by (bit_vector);
    assert((0o010644u32 & 0o170000u32) == 0o010000u32) by (bit_vector);
    let link = agent_file_entry_kind(0o120777, 0o170000, 0o040000, 0o100000, 0o120000);
    let fifo = agent_file_entry_kind(0o010644, 0o170000, 0o040000, 0o100000, 0o120000);
    assert(link is Symlink && fifo is Other);
}

pub fn check_agent_file_hidden(name: &[u8]) {
    let hidden = agent_file_hidden(name);
    assert(hidden ==> name@.len() > 0 && name@[0] == b'.'); // checks agent_file_hidden_rule with filesystem_rules_client::check_agent_file_hidden in filesystem_rules::agent_file_listing_keeps_native_kind_and_hidden_name
    let dot: &[u8] = &[b'.', b'a'];
    let middle: &[u8] = &[b'a', b'.'];
    assert(dot@ =~= seq![b'.', b'a']);
    assert(middle@ =~= seq![b'a', b'.']);
    let shown = agent_file_hidden(middle);
    let hidden = agent_file_hidden(dot);
    let none = agent_file_hidden(&[]);
    assert(!shown && hidden && !none);
}

pub fn check_agent_file_entry_size(native: i64) {
    let size = agent_file_entry_size(native);
    assert(native < 0 ==> size == 0); // checks agent_file_entry_size_rule with filesystem_rules_client::check_agent_file_entry_size in filesystem_rules::agent_file_listing_keeps_native_kind_and_hidden_name
    assert(native >= 0 ==> size as int == native as int);
    let negative = agent_file_entry_size(-1);
    let positive = agent_file_entry_size(6);
    assert(negative == 0 && positive == 6);
}

pub fn check_agent_file_error(kind: AgentFileErrorKind, errno: Option<i32>, loop_code: i32, directory_code: i32) {
    let ghost rule_is_missing = kind is Missing;
    let result = agent_file_error(kind, errno, loop_code, directory_code);
    assert(rule_is_missing ==> result is Missing); // checks agent_file_error_rule with filesystem_rules_client::check_agent_file_error in filesystem_rules::agent_file_error_prioritizes_typed_not_found_and_permission_denied
    assert(result is Traversal ==> errno == Some(loop_code) || errno == Some(directory_code));
    let missing = agent_file_error(AgentFileErrorKind::Missing, Some(20), 62, 20);
    let denied = agent_file_error(AgentFileErrorKind::Denied, Some(62), 62, 20);
    let traversal = agent_file_error(AgentFileErrorKind::Other, Some(20), 62, 20);
    let unavailable = agent_file_error(AgentFileErrorKind::Other, None, 62, 20);
    assert(missing is Missing && denied is Denied && traversal is Traversal && unavailable is Unavailable);
}

pub fn check_agent_file_cleanup_error(code: &[u8]) {
    let log = agent_file_cleanup_error(code);
    assert(code@ == b"file_not_found"@ ==> !log); // checks agent_file_cleanup_error_rule with filesystem_rules_client::check_agent_file_cleanup_error in filesystem_rules::agent_file_cleanup_ignores_only_the_exact_missing_code
    let missing_code: &[u8] = b"file_not_found";
    let other_code: &[u8] = &[];
    assert(missing_code@ =~= b"file_not_found"@);
    assert(other_code@.len() == 0 && b"file_not_found"@.len() == 14);
    let absent = agent_file_cleanup_error(missing_code);
    let other = agent_file_cleanup_error(other_code);
    assert(!absent);
    assert(other);
}


pub fn check_agent_file_identity(owner: &[u8], observed: u64, sandbox: &[u8], generation: u64) {
    let accepted = agent_file_identity(Some((owner, observed)), sandbox, generation);
    assert(accepted ==> observed == generation); // checks agent_file_identity_rule with filesystem_rules_client::check_agent_file_identity in filesystem_rules::agent_file_identity_requires_the_validated_owner_and_generation
    assert(accepted == (owner@ == sandbox@ && observed == generation));
    let invalid = agent_file_identity(None, b"owner", 3);
    let wrong_generation = agent_file_identity(Some((b"owner", 4)), b"owner", 3);
    let exact = agent_file_identity(Some((b"owner", 3)), b"owner", 3);
    assert(!invalid && !wrong_generation && exact);
}

pub fn check_agent_home_parent(kind: AgentFileEntryKind, error: i32) {
    let parent = agent_home_parent::<i32>(Ok(kind));
    assert((parent is Directory) == (kind is Directory)); // checks agent_home_parent_rule with filesystem_rules_client::check_agent_home_parent in filesystem_rules::agent_home_parents_require_real_directories
    let missing = agent_home_parent(Err((HomeIoKind::Missing, error)));
    let failed = agent_home_parent(Err((HomeIoKind::Other, error)));
    let symlink = agent_home_parent::<i32>(Ok(AgentFileEntryKind::Symlink));
    assert(missing is Missing && failed == HomeParent::Unavailable(error) && symlink is WrongType);
}

pub fn check_agent_home_presence(kind: HomeIoKind, error: i32) {
    let observed = agent_home_presence(Err((kind, error)));
    assert((observed == Ok(false)) == (kind is Missing)); // checks agent_home_presence_rule with filesystem_rules_client::check_agent_home_presence in filesystem_rules::agent_home_presence_distinguishes_absence_and_errors
    let found = agent_home_presence::<i32>(Ok(()));
    let unavailable = agent_home_presence(Err((HomeIoKind::Other, 8)));
    assert(found == Ok(true) && unavailable == Err(8));
}

pub fn check_agent_home_collision(kind: HomeIoKind) {
    let collision = agent_home_collision(kind);
    assert(collision == (kind is Occupied)); // checks agent_home_collision_rule with filesystem_rules_client::check_agent_home_collision in filesystem_rules::agent_home_presence_distinguishes_absence_and_errors
    let retry = agent_home_collision(HomeIoKind::Occupied);
    let missing = agent_home_collision(HomeIoKind::Missing);
    assert(retry && !missing);
}

pub fn check_agent_home_plan_count(files: usize, links: usize, skills: usize, max_entries: usize, max_skills: usize) {
    let count = agent_home_plan_count(files, links, skills, max_entries, max_skills);
    assert(count is Allowed ==> skills <= max_skills); // checks agent_home_plan_count_rule with filesystem_rules_client::check_agent_home_plan_count in filesystem_rules::agent_home_plan_limits_preserve_refusal_order
    assert(count is Allowed ==> files as int + links as int + skills as int <= max_entries);
    let last = agent_home_plan_count(8063, 1, 128, 8192, 128);
    let excess = agent_home_plan_count(8064, 1, 128, 8192, 128);
    let overflow = agent_home_plan_count(usize::MAX, 0, 1, 8192, 0);
    assert(last is Allowed && excess is Limit && overflow is Overflow);
}

pub fn check_agent_home_file_bytes(total: usize, bytes: usize, maximum: usize) {
    let next = agent_home_file_bytes(total, bytes, maximum);
    assert(bytes > maximum ==> next is Oversize); // checks agent_home_file_bytes_rule with filesystem_rules_client::check_agent_home_file_bytes in filesystem_rules::agent_home_plan_limits_preserve_refusal_order
    assert(next matches HomeFileBytes::Total(value) ==> value as int == total as int + bytes as int);
    let exact = agent_home_file_bytes(5, 16777216, 16777216);
    let excess = agent_home_file_bytes(usize::MAX, 16777217, 16777216);
    let overflow = agent_home_file_bytes(usize::MAX, 1, 16777216);
    assert(exact == HomeFileBytes::Total(16777221) && excess is Oversize && overflow is Overflow);
}

pub fn check_agent_home_total_bytes(total: usize, maximum: usize) {
    let valid = agent_home_total_bytes(total, maximum);
    assert(valid == (total <= maximum)); // checks agent_home_total_bytes_rule with filesystem_rules_client::check_agent_home_total_bytes in filesystem_rules::agent_home_plan_limits_preserve_refusal_order
    let last = agent_home_total_bytes(67108864, 67108864);
    let excess = agent_home_total_bytes(67108865, 67108864);
    assert(last && !excess);
}

pub fn check_agent_home_probe_target(adopting: bool) {
    let probe = agent_home_probe_target(adopting);
    assert(probe == !adopting); // checks agent_home_probe_target_rule with filesystem_rules_client::check_agent_home_probe_target in filesystem_rules::agent_home_stage_names_distinguish_adoption_and_attempts
    let fresh = agent_home_probe_target(false);
    let existing = agent_home_probe_target(true);
    assert(fresh && !existing);
}

pub fn check_agent_home_stage_suffix(attempt: u32) {
    let suffix = agent_home_stage_suffix(attempt);
    assert(attempt == 0 ==> suffix is None); // checks agent_home_stage_suffix_rule with filesystem_rules_client::check_agent_home_stage_suffix in filesystem_rules::agent_home_stage_names_distinguish_adoption_and_attempts
    assert(attempt > 0 ==> suffix == Some(attempt));
    let first = agent_home_stage_suffix(0);
    let last = agent_home_stage_suffix(u32::MAX);
    assert(first is None && last == Some(u32::MAX));
}

pub fn check_agent_home_entry_kind(kind: HomePlannedKind, observed: AgentFileEntryKind) {
    let valid = agent_home_entry_kind(kind, observed);
    assert(valid && kind is Skill ==> observed is Directory); // checks agent_home_entry_kind_rule with filesystem_rules_client::check_agent_home_entry_kind in filesystem_rules::agent_home_entries_match_the_exact_planned_kind
    assert(valid && kind is Symlink ==> observed is Symlink);
    assert(valid && kind is File ==> observed is Regular);
    let file = agent_home_entry_kind(HomePlannedKind::File, AgentFileEntryKind::Regular);
    let link = agent_home_entry_kind(HomePlannedKind::File, AgentFileEntryKind::Symlink);
    assert(file && !link);
}

pub fn check_agent_home_plan_slot(previous: Option<i32>) {
    let free = agent_home_plan_slot(previous);
    assert(free == (previous is None)); // checks agent_home_plan_slot_rule with filesystem_rules_client::check_agent_home_plan_slot in filesystem_rules::agent_home_entries_match_the_exact_planned_kind
    let fresh = agent_home_plan_slot(None::<i32>);
    let occupied = agent_home_plan_slot(Some(0));
    assert(fresh && !occupied);
}

pub fn check_agent_home_link_text(target: &[u8]) {
    let valid = agent_home_link_text(target);
    assert(valid ==> target@.len() > 0); // checks agent_home_link_text_rule with filesystem_rules_client::check_agent_home_link_text in filesystem_rules::agent_home_entries_match_the_exact_planned_kind
    assert(valid ==> forall|i: int| 0 <= i < target@.len() ==> #[trigger] target@[i] != 0);
    let okay: &[u8] = &[7u8];
    let bad: &[u8] = &[7u8, 0u8];
    assert(okay@ =~= seq![7u8] && bad@ =~= seq![7u8, 0u8]);
    let normal = agent_home_link_text(okay);
    let nul = agent_home_link_text(bad);
    let empty = agent_home_link_text(&[]);
    assert(normal && !nul && !empty);
}

pub fn check_agent_home_lexical_prefix(path: &[PathPart<'_>], root: &[PathPart<'_>]) {
    let inside = agent_home_lexical_prefix(path, root);
    assert(inside ==> root@.len() <= path@.len()); // checks agent_home_lexical_prefix_rule with filesystem_rules_client::check_agent_home_lexical_prefix in filesystem_rules::agent_home_link_paths_keep_lexical_root_and_components
    let root: &[PathPart<'_>] = &[PathPart::Root];
    let empty: &[PathPart<'_>] = &[];
    assert(root@ =~= seq![PathPart::Root]);
    assert(empty@.len() == 0);
    assert forall|i: int| 0 <= i < root@.len()
        implies path_part_matches(#[trigger] root@[i], root@[i]) by {
        assert(i == 0);
    };
    let exact = agent_home_lexical_prefix(root, root);
    let different = agent_home_lexical_prefix(empty, root);
    assert(exact);
    assert(!different);
}

pub fn check_agent_home_lexical_pop(last: Option<PathPart<'_>>) {
    let pop = agent_home_lexical_pop(last);
    assert(pop ==> last is Some); // checks agent_home_lexical_pop_rule with filesystem_rules_client::check_agent_home_lexical_pop in filesystem_rules::agent_home_link_paths_keep_lexical_root_and_components
    let root = agent_home_lexical_pop(Some(PathPart::Root));
    let child = agent_home_lexical_pop(Some(PathPart::Normal(b"file")));
    assert(!root && child);
}

pub fn check_agent_home_verify_in_stage(skills: usize) {
    let verify = agent_home_verify_in_stage(skills);
    assert(verify == (skills == 0)); // checks agent_home_verify_in_stage_rule with filesystem_rules_client::check_agent_home_verify_in_stage in filesystem_rules::agent_home_template_parallelism_and_stage_verification
    let empty = agent_home_verify_in_stage(0);
    let one = agent_home_verify_in_stage(1);
    assert(empty && !one);
}

pub fn check_agent_home_template_entry(symlink: bool, directory: bool, file: bool) {
    let action = agent_home_template_entry(symlink, directory, file);
    assert(symlink ==> action is SkipSymlink); // checks agent_home_template_entry_rule with filesystem_rules_client::check_agent_home_template_entry in filesystem_rules::agent_home_template_selects_only_native_directory_and_file_entries
    assert(action is Copy ==> !symlink && !directory && file);
    let skip_link = agent_home_template_entry(true, true, true);
    let direct = agent_home_template_entry(false, true, false);
    let copy = agent_home_template_entry(false, false, true);
    let other = agent_home_template_entry(false, false, false);
    assert(skip_link is SkipSymlink && direct is Traverse && copy is Copy && other is Skip);
}

pub fn check_agent_home_template_hardlink(first: Option<PathPart<'_>>, name: Option<&[u8]>) {
    let allowed = agent_home_template_hardlink(first, name);
    assert(allowed ==> first is Some && name is Some); // checks agent_home_template_hardlink_rule with filesystem_rules_client::check_agent_home_template_hardlink in filesystem_rules::agent_home_template_hardlinks_only_non_database_skills
    let skill: &[u8] = b"skills";
    let ordinary: &[u8] = &[b'a'];
    let database: &[u8] = b".db";
    assert(skill@ =~= b"skills"@);
    assert(ordinary@ =~= seq![b'a']);
    assert(database@ =~= b".db"@);
    assert forall|i: int| 0 <= i < b".db"@.len()
        implies #[trigger] database@[0 + i] == b".db"@[i] by {
        assert(database@ == b".db"@);
    };
    assert(cma_runtime::enforcement::matches_at(database@, b".db"@, 0));
    assert forall|i: int| !#[trigger] cma_runtime::enforcement::matches_at(ordinary@, b".sqlite"@, i) by {
        assert(ordinary@.len() == 1 && b".sqlite"@.len() == 7);
    };
    let copied = agent_home_template_hardlink(Some(PathPart::Normal(skill)), Some(database));
    let cached = agent_home_template_hardlink(Some(PathPart::Normal(skill)), Some(ordinary));
    assert(!copied);
    assert(cached);
}

pub fn check_agent_home_template_worker(previous: Option<HomeTemplateFailure<i32>>, joined: Result<Result<(), i32>, i32>) {
    let ghost retained = previous;
    let next = agent_home_template_worker(previous, joined);
    assert(retained is Some ==> next == retained); // checks agent_home_template_worker_rule with filesystem_rules_client::check_agent_home_template_worker in filesystem_rules::agent_home_template_keeps_first_copy_or_panic_failure
    let error = agent_home_template_worker(None, Ok::<Result<(), i32>, i32>(Err(6)));
    let panic = agent_home_template_worker::<i32, i32>(None, Err(7));
    let succeeded = agent_home_template_worker::<i32, i32>(None, Ok(Ok(())));
    assert(error == Some(HomeTemplateFailure::Copy(6)) && panic == Some(HomeTemplateFailure::Panic));
    assert(succeeded is None);
}

pub fn check_agent_home_template_chunk(entries: usize) {
    let chunk = agent_home_template_chunk(entries);
    assert(chunk is None ==> entries <= 1); // checks agent_home_template_chunk_rule with filesystem_rules_client::check_agent_home_template_chunk in filesystem_rules::agent_home_template_parallelism_and_stage_verification
    assert(entries > 1 ==> (chunk matches Some(width) && width > 0));
    let one = agent_home_template_chunk(1);
    let four = agent_home_template_chunk(4);
    let five = agent_home_template_chunk(5);
    assert(one is None && four == Some(1) && five == Some(2));
}

pub fn check_agent_home_template_ready(path: i32, ready: bool) {
    let reuse = agent_home_template_ready(path, ready);
    assert(ready ==> reuse == Some(path)); // checks agent_home_template_ready_rule with filesystem_rules_client::check_agent_home_template_ready in filesystem_rules::agent_home_template_no_replace_requires_a_ready_winner
    let unfinished = agent_home_template_ready(9, false);
    let finished = agent_home_template_ready(9, true);
    assert(unfinished is None && finished == Some(9));
}

pub fn check_agent_home_template_publish(error: i32, ready: bool) {
    let cleanup = agent_home_template_publish(Err((error, ready)));
    assert(!ready ==> cleanup == Err(error)); // checks agent_home_template_publish_rule with filesystem_rules_client::check_agent_home_template_publish in filesystem_rules::agent_home_template_no_replace_requires_a_ready_winner
    let fresh = agent_home_template_publish::<i32>(Ok(()));
    let raced = agent_home_template_publish(Err((5, true)));
    assert(fresh == Ok(false) && raced == Ok(true));
}

pub fn check_checkpoint_capture_room(buffered: u64, incoming: u64, limit: u64) {
    let fits = checkpoint_capture_room(buffered, incoming, limit);
    assert(buffered as int + incoming as int == limit ==> fits); // checks checkpoint_capture_room_rule with filesystem_rules_client::check_checkpoint_capture_room in filesystem_rules::checkpoint_capture_bounds_and_native_io_counts
    let exact = checkpoint_capture_room(5, 3, 8);
    let excess = checkpoint_capture_room(5, 4, 8);
    let saturated = checkpoint_capture_room(u64::MAX, 1, u64::MAX);
    assert(exact && !excess && saturated);
}

pub fn check_checkpoint_capture_source(kind: AgentFileEntryKind, size: u64, retained: u64) {
    let current = checkpoint_capture_source(kind, size, retained);
    assert(current ==> kind is Regular); // checks checkpoint_capture_source_rule with filesystem_rules_client::check_checkpoint_capture_source in filesystem_rules::checkpoint_capture_binds_native_type_extent_and_digest
    assert(current ==> size == retained);
    let file = checkpoint_capture_source(AgentFileEntryKind::Regular, 7, 7);
    let link = checkpoint_capture_source(AgentFileEntryKind::Symlink, 7, 7);
    assert(file && !link);
}

pub fn check_checkpoint_capture_copy(captured: u64, retained: u64, digest: &[u8], expected: Option<&[u8]>) {
    let matched = checkpoint_capture_copy(captured, retained, digest, expected);
    assert(matched ==> captured == retained); // checks checkpoint_capture_copy_rule with filesystem_rules_client::check_checkpoint_capture_copy in filesystem_rules::checkpoint_capture_binds_native_type_extent_and_digest
    assert(matched ==> (expected matches Some(value) && digest@ == value@));
    let first: &[u8] = &[7u8];
    let other: &[u8] = &[8u8];
    assert(first@ =~= seq![7u8] && other@ =~= seq![8u8]);
    let exact = checkpoint_capture_copy(4, 4, first, Some(first));
    let corrupt = checkpoint_capture_copy(4, 4, first, Some(other));
    assert(exact && !corrupt);
}

pub fn check_checkpoint_capture_temporary(directory: bool) {
    let removal = checkpoint_capture_temporary(directory);
    assert(directory ==> removal is Directory); // checks checkpoint_capture_temporary_rule with filesystem_rules_client::check_checkpoint_capture_temporary in filesystem_rules::checkpoint_capture_temporary_effect_and_clock_default
    let file = checkpoint_capture_temporary(false);
    let dir = checkpoint_capture_temporary(true);
    assert(file is File && dir is Directory);
}

pub fn check_checkpoint_capture_eof(bytes: usize) {
    let eof = checkpoint_capture_eof(bytes);
    assert(eof == (bytes == 0)); // checks checkpoint_capture_eof_rule with filesystem_rules_client::check_checkpoint_capture_eof in filesystem_rules::checkpoint_capture_bounds_and_native_io_counts
    let zero = checkpoint_capture_eof(0);
    let one = checkpoint_capture_eof(1);
    assert(zero && !one);
}

pub fn check_checkpoint_capture_written(buffered: u64, written: u64) {
    let next = checkpoint_capture_written(buffered, written);
    assert(buffered as int + written as int <= u64::MAX ==> next is Some); // checks checkpoint_capture_written_rule with filesystem_rules_client::check_checkpoint_capture_written in filesystem_rules::checkpoint_capture_bounds_and_native_io_counts
    let exact = checkpoint_capture_written(5, 3);
    let overflow = checkpoint_capture_written(u64::MAX, 1);
    assert(exact == Some(8) && overflow is None);
}

pub fn check_checkpoint_capture_timestamp(nanos: Option<u128>) {
    let stamp = checkpoint_capture_timestamp(nanos);
    assert(nanos is None ==> stamp == 0); // checks checkpoint_capture_timestamp_rule with filesystem_rules_client::check_checkpoint_capture_timestamp in filesystem_rules::checkpoint_capture_temporary_effect_and_clock_default
    let before = checkpoint_capture_timestamp(None);
    let after = checkpoint_capture_timestamp(Some(9));
    assert(before == 0 && after == 9);
}

pub fn check_checkpoint_capture_path_equal(left: &[PathPart<'_>], right: &[PathPart<'_>]) {
    let same = checkpoint_capture_path_equal(left, right);
    assert(same ==> left@.len() == right@.len()); // checks checkpoint_capture_path_equal_rule with filesystem_rules_client::check_checkpoint_capture_path_equal in filesystem_rules::checkpoint_capture_exclusions_compare_complete_paths
    let root: &[PathPart<'_>] = &[PathPart::Root];
    let empty: &[PathPart<'_>] = &[];
    assert(root@ =~= seq![PathPart::Root]);
    assert(empty@.len() == 0);
    let exact = checkpoint_capture_path_equal(empty, empty);
    let partial = checkpoint_capture_path_equal(empty, root);
    assert(exact && !partial);
}

pub fn check_repository_commit_text(value: &[u8]) {
    let okay = repository_commit_text(value);
    assert(okay ==> value@.len() == 40 || value@.len() == 64); // checks repository_commit_text_rule with filesystem_rules_client::check_repository_commit_text in filesystem_rules::repository_commit_identifiers_and_selected_authority
    let short = repository_commit_text(&[]);
    assert(!short);
    assert(okay == ((value@.len() == 40 || value@.len() == 64)
        && forall|i: int| 0 <= i < value@.len() ==> cma_runtime::enforcement::lower_hex_digit(#[trigger] value@[i])));
}

pub fn check_repository_retained_bytes(retained: Option<&[u8]>, observed: &[u8]) {
    let allowed = repository_retained_bytes(retained, observed);
    assert(retained is None ==> allowed); // checks repository_retained_bytes_rule with filesystem_rules_client::check_repository_retained_bytes in filesystem_rules::repository_commit_identifiers_and_selected_authority
    assert(allowed && retained is Some ==> retained->Some_0@ == observed@);
    let exact = repository_retained_bytes(Some(observed), observed);
    let absent = repository_retained_bytes(None, &[]);
    assert(exact && absent);
}

pub fn check_repository_public_admission(selected: bool, retained: Option<&[u8]>, commit: &[u8]) {
    let result = repository_public_admission(selected, retained, commit);
    assert(selected ==> result is SelectedConnection); // checks repository_public_admission_rule with filesystem_rules_client::check_repository_public_admission in filesystem_rules::repository_commit_identifiers_and_selected_authority
    let existing = repository_public_admission(true, None, b"commit");
    let direct = repository_public_admission(false, None, b"commit");
    assert(existing is SelectedConnection && direct is Allowed);
}

pub fn check_repository_selected_binding(selected: bool, requested: Option<&[u8]>, observed: &[u8]) {
    let allowed = repository_selected_binding(selected, requested, observed);
    assert(selected && requested is None ==> !allowed); // checks repository_selected_binding_rule with filesystem_rules_client::check_repository_selected_binding in filesystem_rules::repository_commit_identifiers_and_selected_authority
    assert(selected && allowed ==> (requested matches Some(value) && value@ == observed@));
    let exact = repository_selected_binding(true, Some(observed), observed);
    let missing = repository_selected_binding(true, None, observed);
    assert(exact && !missing);
}

pub fn check_repository_http_read(status: u16, public: bool) {
    let result = repository_http_read(status, public);
    assert(public && result is Read ==> status == 200); // checks repository_http_read_rule with filesystem_rules_client::check_repository_http_read in filesystem_rules::repository_read_status_preserves_public_and_connected_precedence
    assert(!public ==> ((result is Read) == (200 <= status <= 299)));
    let public_ok = repository_http_read(200, true);
    let public_other = repository_http_read(201, true);
    let missing = repository_http_read(404, false);
    let gone = repository_http_read(410, true);
    assert(public_ok is Read && public_other is Unavailable && missing is Missing && gone is PublicGone);
}

pub fn check_repository_archive_mode(mode: u32) {
    let allowed = repository_archive_mode(mode);
    assert(mode & 0o170000 == 0o010000 ==> !allowed); // checks repository_archive_mode_rule with filesystem_rules_client::check_repository_archive_mode in filesystem_rules::repository_archive_modes_and_extent_are_exact
    assert(0o100644u32 & 0o170000u32 == 0o100000u32) by (bit_vector);
    let file = repository_archive_mode(0o100644);
    assert(file);
    assert(0o010644u32 & 0o170000u32 == 0o010000u32) by (bit_vector);
    let fifo = repository_archive_mode(0o010644);
    assert(!fifo);
}

pub fn check_repository_archive_default_mode(mode: Option<u32>, directory: bool) {
    let output = repository_archive_default_mode(mode, directory);
    assert(mode is Some ==> output == mode->Some_0); // checks repository_archive_default_mode_rule with filesystem_rules_client::check_repository_archive_default_mode in filesystem_rules::repository_archive_modes_and_extent_are_exact
    let default_dir = repository_archive_default_mode(None, true);
    let default_file = repository_archive_default_mode(None, false);
    let retained = repository_archive_default_mode(Some(0o120777), false);
    assert(default_dir == 0o040755 && default_file == 0o100644 && retained == 0o120777);
}

pub fn check_repository_archive_link(mode: u32) {
    let link = repository_archive_link(mode);
    assert(link ==> mode & 0o170000 == 0o120000); // checks repository_archive_link_rule with filesystem_rules_client::check_repository_archive_link in filesystem_rules::repository_archive_modes_and_extent_are_exact
    assert(0o120777u32 & 0o170000u32 == 0o120000u32) by (bit_vector);
    assert(0o100777u32 & 0o170000u32 == 0o100000u32) by (bit_vector);
    let symlink = repository_archive_link(0o120777);
    let file = repository_archive_link(0o100777);
    assert(symlink && !file);
}

pub fn check_repository_archive_permissions(mode: u32) {
    let permission = repository_archive_permissions(mode);
    assert(mode & 0o111 == 0 ==> permission == 0o644); // checks repository_archive_permissions_rule with filesystem_rules_client::check_repository_archive_permissions in filesystem_rules::repository_archive_modes_and_extent_are_exact
    assert(0o100640u32 & 0o111u32 == 0u32) by (bit_vector);
    assert(0o100001u32 & 0o111u32 == 1u32) by (bit_vector);
    let file = repository_archive_permissions(0o100640);
    let executable = repository_archive_permissions(0o100001);
    assert(file == 0o644 && executable == 0o755);
}

pub fn check_repository_source_pin(kind: AgentFileEntryKind, bytes: u64) {
    let valid = repository_source_pin(kind, bytes);
    assert(valid ==> bytes <= 64); // checks repository_source_pin_rule with filesystem_rules_client::check_repository_source_pin in filesystem_rules::repository_commit_identifiers_and_selected_authority
    assert(valid ==> kind is Regular);
    let last = repository_source_pin(AgentFileEntryKind::Regular, 64);
    let excess = repository_source_pin(AgentFileEntryKind::Regular, 65);
    let symlink = repository_source_pin(AgentFileEntryKind::Symlink, 64);
    assert(last && !excess && !symlink);
}

pub fn check_repository_git_component(component: &[u8]) {
    let protected = repository_git_component(component);
    assert(protected ==> component@.len() == 4); // checks repository_git_component_rule with filesystem_rules_client::check_repository_git_component in filesystem_rules::repository_archive_paths_keep_root_and_metadata_guards
    let git: &[u8] = &[b'.', b'G', b'i', b'T'];
    assert(git@ =~= seq![b'.', b'G', b'i', b'T']);
    let metadata = repository_git_component(git);
    let empty = repository_git_component(&[]);
    assert(metadata && !empty);
}

pub fn check_repository_archive_path(relative: &[u8], directory: bool) {
    let path = repository_archive_path(relative, directory);
    assert(relative@.len() == 0 && !directory ==> path is InvalidRoot); // checks repository_archive_path_rule with filesystem_rules_client::check_repository_archive_path in filesystem_rules::repository_archive_paths_keep_root_and_metadata_guards
    let invalid = repository_archive_path(&[], false);
    let root = repository_archive_path(&[], true);
    assert(invalid is InvalidRoot && root is Root);
}

pub fn check_repository_archive_extent(decoded: u64, expected: u64) {
    let extent = repository_archive_extent(decoded, expected);
    assert(extent ==> decoded == expected); // checks repository_archive_extent_rule with filesystem_rules_client::check_repository_archive_extent in filesystem_rules::repository_archive_modes_and_extent_are_exact
    let exact = repository_archive_extent(8, 8);
    let short = repository_archive_extent(7, 8);
    assert(exact && !short);
}

pub fn check_repository_reference(requested: Option<&str>, fallback: Option<&str>) {
    let selected = repository_reference(requested, fallback);
    assert(requested is Some ==> selected == requested); // checks repository_reference_rule with filesystem_rules_client::check_repository_reference in filesystem_rules::repository_commit_identifiers_and_selected_authority
    let explicit = repository_reference(Some("topic"), Some("main"));
    let empty = repository_reference(None, None);
    assert(explicit == Some("topic") && empty is None);
}


pub fn check_repository_archive_placement(ancestors: &[Option<bool>], mode: u32, directory: bool) {
    let placement = repository_archive_placement(ancestors, mode, directory);
    assert(placement is Shadowed ==> exists|i: int| 0 <= i < ancestors@.len() && (#[trigger] ancestors@[i]) == Some(false)); // checks repository_archive_placement_rule with filesystem_rules_client::check_repository_archive_placement in filesystem_rules::repository_archive_shadows_precede_directory_links
    assert(placement is DirectoryLink ==> directory && mode & 0o170000 == 0o120000);
    let blocked: &[Option<bool>] = &[Some(true), Some(false)];
    let ordinary: &[Option<bool>] = &[None, Some(true)];
    assert(blocked@ =~= seq![Some(true), Some(false)]);
    assert(ordinary@ =~= seq![None, Some(true)]);
    assert(0o120777u32 & 0o170000u32 == 0o120000u32) by (bit_vector);
    assert(0o040755u32 & 0o170000u32 == 0o040000u32) by (bit_vector);
    let shadow = repository_archive_placement(blocked, 0o120777, true);
    let link = repository_archive_placement(ordinary, 0o120777, true);
    let directory = repository_archive_placement(ordinary, 0o040755, true);
    assert(shadow is Shadowed && link is DirectoryLink && directory is Accepted);
}

pub fn check_workspace_removal_location(observed: Option<&[u8]>, expected: &[u8], position: usize) {
    let location = workspace_removal_location(observed, expected, position);
    assert(location is Successor ==> position == 0); // checks workspace_removal_location_rule with filesystem_rules_client::check_workspace_removal_location in filesystem_rules::workspace_removal_distinguishes_original_and_successor
    assert(location is Original ==> (observed matches Some(identity) && identity@ == expected@));
    let original = workspace_removal_location(Some(expected), expected, 1);
    let missing = workspace_removal_location(None, expected, 0);
    let one: &[u8] = &[1u8];
    let two: &[u8] = &[2u8];
    assert(one@ =~= seq![1u8] && two@ =~= seq![2u8]);
    let successor = workspace_removal_location(Some(one), two, 0);
    let conflict = workspace_removal_location(Some(one), two, 2);
    assert(original is Original && missing is Absent && successor is Successor && conflict is Unexpected);
}

pub fn check_workspace_removal_ambiguous(existing: Option<i32>) {
    let ambiguous = workspace_removal_ambiguous(existing);
    assert(ambiguous == (existing is Some)); // checks workspace_removal_ambiguous_rule with filesystem_rules_client::check_workspace_removal_ambiguous in filesystem_rules::workspace_removal_distinguishes_original_and_successor
    let first = workspace_removal_ambiguous(None::<i32>);
    let second = workspace_removal_ambiguous(Some(3));
    assert(!first && second);
}

pub fn check_workspace_removal_identity(expected: u64, observed: u64) {
    let same = workspace_removal_identity(expected, observed);
    assert(same == (expected == observed)); // checks workspace_removal_identity_rule with filesystem_rules_client::check_workspace_removal_identity in filesystem_rules::workspace_removal_binds_directory_marker_and_mount
    let exact = workspace_removal_identity(2, 2);
    let changed = workspace_removal_identity(2, 3);
    assert(exact && !changed);
}

pub fn check_workspace_removal_marker(kind: AgentFileEntryKind, bytes: u64) {
    let allowed = workspace_removal_marker(kind, bytes);
    assert(allowed ==> bytes <= 64); // checks workspace_removal_marker_rule with filesystem_rules_client::check_workspace_removal_marker in filesystem_rules::workspace_removal_binds_directory_marker_and_mount
    assert(allowed ==> kind is Regular);
    let last = workspace_removal_marker(AgentFileEntryKind::Regular, 64);
    let excess = workspace_removal_marker(AgentFileEntryKind::Regular, 65);
    let foreign = workspace_removal_marker(AgentFileEntryKind::Symlink, 64);
    assert(last && !excess && !foreign);
}

pub fn check_workspace_removal_component(part: PathPart<'_>) {
    let allowed = workspace_removal_component(part);
    assert(allowed == (part is Normal)); // checks workspace_removal_component_rule with filesystem_rules_client::check_workspace_removal_component in filesystem_rules::workspace_removal_binds_directory_marker_and_mount
    let child = workspace_removal_component(PathPart::Normal(b"child"));
    let parent = workspace_removal_component(PathPart::Parent);
    assert(child && !parent);
}

pub fn check_workspace_removal_prefix(held: bool, workspace: Option<&str>) {
    let prefix = workspace_removal_prefix(held, workspace);
    assert(held ==> prefix is Held); // checks workspace_removal_prefix_rule with filesystem_rules_client::check_workspace_removal_prefix in filesystem_rules::workspace_removal_trash_namespace_and_artifact
    assert(prefix matches WorkspaceTrashPrefix::Workspace(id) ==> workspace == Some(id));
    let legacy = workspace_removal_prefix(false, None);
    let qualified = workspace_removal_prefix(false, Some("name"));
    assert(legacy is Legacy && qualified == WorkspaceTrashPrefix::Workspace("name"));
}

pub fn check_workspace_removal_record_source(historical: bool, saved: Option<i32>, name: i32) {
    let source = workspace_removal_record_source(historical, saved, name);
    assert(historical && saved is None ==> source is None); // checks workspace_removal_record_source_rule with filesystem_rules_client::check_workspace_removal_record_source in filesystem_rules::workspace_removal_recorded_source_is_scope_bound
    assert(saved is Some ==> source == saved);
    let ordinary = workspace_removal_record_source(false, None, 5);
    let recorded = workspace_removal_record_source(true, Some(4), 5);
    assert(ordinary == Some(5) && recorded == Some(4));
}

pub fn check_workspace_removal_source(
    historical: bool, source: &[PathPart<'_>], published: &[PathPart<'_>],
    preparing: &[PathPart<'_>], removing: &[PathPart<'_>],
) {
    let allowed = workspace_removal_source(historical, source, published, preparing, removing);
    assert(!historical && allowed ==> source@.len() == published@.len()); // checks workspace_removal_source_rule with filesystem_rules_client::check_workspace_removal_source in filesystem_rules::workspace_removal_recorded_source_is_scope_bound
    let empty: &[PathPart<'_>] = &[];
    let root: &[PathPart<'_>] = &[PathPart::Root];
    assert(empty@.len() == 0 && root@.len() == 1);
    let exact = workspace_removal_source(false, empty, empty, root, root);
    let refused = workspace_removal_source(false, root, empty, root, root);
    assert(exact && !refused);
}

pub fn check_workspace_removal_artifact(kind: AgentFileEntryKind) {
    let read = workspace_removal_artifact(kind);
    assert((read == Some(true)) == (kind is Directory)); // checks workspace_removal_artifact_rule with filesystem_rules_client::check_workspace_removal_artifact in filesystem_rules::workspace_removal_trash_namespace_and_artifact
    let link = workspace_removal_artifact(AgentFileEntryKind::Symlink);
    let file = workspace_removal_artifact(AgentFileEntryKind::Regular);
    assert(link is None && file == Some(false));
}

pub fn check_workspace_removal_digest(length: usize) {
    let qualified = workspace_removal_digest(length);
    assert(qualified == (length == 64)); // checks workspace_removal_digest_rule with filesystem_rules_client::check_workspace_removal_digest in filesystem_rules::workspace_removal_trash_namespace_and_artifact
    let exact = workspace_removal_digest(64);
    let short = workspace_removal_digest(63);
    assert(exact && !short);
}

pub fn check_workspace_removal_live(presence: Presence, name: i32) {
    let source = workspace_removal_live(presence, name);
    assert(!(presence is Original) ==> source is None); // checks workspace_removal_live_rule with filesystem_rules_client::check_workspace_removal_live in filesystem_rules::workspace_removal_recorded_source_is_scope_bound
    assert(presence is Original ==> source == Some(name));
    let existing = workspace_removal_live(Presence::Original, 7);
    let absent = workspace_removal_live(Presence::Absent, 7);
    let successor = workspace_removal_live(Presence::Successor, 7);
    assert(existing == Some(7) && absent is None && successor is None);
}

pub fn check_workspace_removal_inspection(historical: bool) {
    let all = workspace_removal_inspection(historical);
    assert(all == historical); // checks workspace_removal_inspection_rule with filesystem_rules_client::check_workspace_removal_inspection in filesystem_rules::workspace_removal_recorded_source_is_scope_bound
    let current = workspace_removal_inspection(false);
    let history = workspace_removal_inspection(true);
    assert(!current && history);
}

pub fn check_workspace_removal_parent(parent: HomeParent<i32>) {
    let allowed = workspace_removal_parent(parent);
    assert(allowed == (parent is Directory)); // checks workspace_removal_parent_rule with filesystem_rules_client::check_workspace_removal_parent in filesystem_rules::workspace_removal_binds_directory_marker_and_mount
    let admitted = workspace_removal_parent(HomeParent::<i32>::Directory);
    let missing = workspace_removal_parent(HomeParent::<i32>::Missing);
    let wrong = workspace_removal_parent(HomeParent::<i32>::WrongType);
    let unavailable = workspace_removal_parent(HomeParent::Unavailable(5));
    assert(admitted && !missing && !wrong && !unavailable);
}

pub fn check_workspace_removal_directory(kind: AgentFileEntryKind) {
    let allowed = workspace_removal_directory(kind);
    assert(allowed == (kind is Directory)); // checks workspace_removal_directory_rule with filesystem_rules_client::check_workspace_removal_directory in filesystem_rules::workspace_removal_binds_directory_marker_and_mount
    let admitted = workspace_removal_directory(AgentFileEntryKind::Directory);
    let link = workspace_removal_directory(AgentFileEntryKind::Symlink);
    let file = workspace_removal_directory(AgentFileEntryKind::Regular);
    let other = workspace_removal_directory(AgentFileEntryKind::Other);
    assert(admitted && !link && !file && !other);
}

pub fn check_workspace_removal_trash_name(name: &[u8]) {
    let route = workspace_removal_trash_name(name);
    assert(route is Workspace ==> name@.len() >= 75 && name@[74] == b'-'); // checks workspace_removal_trash_name_rule with filesystem_rules_client::check_workspace_removal_trash_name in filesystem_rules::workspace_removal_trash_name_offsets
    assert(route matches WorkspaceTrashName::Workspace { digest_start, digest_end, operation_start }
        ==> digest_start == 10 && digest_end == 74 && operation_start == 75);
    assert((route is Workspace) == (cma_runtime::enforcement::matches_at(name@, seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'], 0)
        && name@.len() >= 75 && name@[74] == b'-'
        && forall|i: int| 10 <= i < 74 ==> (#[trigger] name@[i]) != b'-'));
    assert(route is Workspace ==> forall|i: int| 10 <= i < 74 ==> (#[trigger] name@[i]) != b'-');
    assert(route is Workspace ==> cma_runtime::enforcement::matches_at(name@, seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'], 0));
    assert((route is Artifact) == cma_runtime::enforcement::matches_at(name@, seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'], 0));
    assert(route matches WorkspaceTrashName::Artifact { operation_start } ==> operation_start == 10);
    let ordinary_name: &[u8] = b"legacy";
    assert(ordinary_name@.len() == 6);
    let ordinary = workspace_removal_trash_name(ordinary_name);
    let artifact_name: &[u8] = &[b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-'];
    assert(artifact_name@ =~= seq![b'~', b'a', b'r', b't', b'i', b'f', b'a', b'c', b't', b'-']);
    let artifact = workspace_removal_trash_name(artifact_name);
    let short_name: &[u8] = &[b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-'];
    assert(short_name@ =~= seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-']);
    assert(!cma_runtime::enforcement::matches_at(short_name@, artifact_name@, 0)) by {
        if cma_runtime::enforcement::matches_at(short_name@, artifact_name@, 0) {
            assert(short_name@[0int + 0] == artifact_name@[0]);
        }
    };
    let short = workspace_removal_trash_name(short_name);
    assert(ordinary is Legacy && short is Legacy);
    assert(artifact == WorkspaceTrashName::Artifact { operation_start: 10 });
    assert(name@.len() == 75 && name@[74] == b'-'
        && name@.subrange(0, 10) == seq![b'w', b'o', b'r', b'k', b's', b'p', b'a', b'c', b'e', b'-']
        && (forall|i: int| 10 <= i < 74 ==> (#[trigger] name@[i]) == b'a')
        ==> route == WorkspaceTrashName::Workspace { digest_start: 10, digest_end: 74, operation_start: 75 });
}

pub fn check_workspace_trash_owned(
    kind: AgentFileEntryKind, device: u64, inode: u64, present_device: u64, present_inode: u64,
) {
    let owned = workspace_trash_owned(kind, device, inode, present_device, present_inode);
    assert(owned == (kind is Directory && device == present_device && inode == present_inode)); // checks workspace_trash_owned_rule with filesystem_rules_client::check_workspace_trash_owned in filesystem_rules::workspace_trash_requires_exact_native_identity
    let original = workspace_trash_owned(AgentFileEntryKind::Directory, 7, 9, 7, 9);
    let foreign = workspace_trash_owned(AgentFileEntryKind::Symlink, 7, 9, 7, 9);
    assert(original && !foreign);
}

pub fn check_workspace_trash_identity_probe(count: usize) {
    let probe = workspace_trash_identity_probe(count);
    assert(probe == (count == 1)); // checks workspace_trash_identity_probe_rule with filesystem_rules_client::check_workspace_trash_identity_probe in filesystem_rules::workspace_trash_requires_exact_native_identity
    let child = workspace_trash_identity_probe(1);
    let nested = workspace_trash_identity_probe(2);
    assert(child && !nested);
}

pub fn check_workspace_trash_record(
    operation: &[u8], workspace: &[u8], name: &[u8],
    saved_operation: &[u8], saved_workspace: &[u8], saved_name: &[u8],
) {
    let matched = workspace_trash_record(operation, workspace, name, saved_operation, saved_workspace, saved_name);
    assert(matched ==> name@ == saved_name@); // checks workspace_trash_record_rule with filesystem_rules_client::check_workspace_trash_record in filesystem_rules::workspace_trash_keeps_original_record_scope
    assert(matched ==> operation@ == saved_operation@ && workspace@ == saved_workspace@);
    let first: &[u8] = &[];
    let second: &[u8] = &[b'x'];
    assert(first@.len() == 0 && second@.len() == 1);
    let exact = workspace_trash_record(first, first, first, first, first, first);
    let wrong = workspace_trash_record(first, first, first, first, first, second);
    assert(exact && !wrong);
}

pub fn check_workspace_trash_successor(historical: bool, presence: Presence) {
    let refusal = workspace_trash_successor(historical, presence);
    assert(refusal == (historical && presence is Successor)); // checks workspace_trash_successor_rule with filesystem_rules_client::check_workspace_trash_successor in filesystem_rules::workspace_trash_keeps_original_record_scope
    let historical_successor = workspace_trash_successor(true, Presence::Successor);
    let current_successor = workspace_trash_successor(false, Presence::Successor);
    let historical_missing = workspace_trash_successor(true, Presence::Absent);
    assert(historical_successor && !current_successor && !historical_missing);
}

pub fn check_workspace_trash_release(presence: Presence) {
    let release = workspace_trash_release(presence);
    assert(release == !(presence is Original)); // checks workspace_trash_release_rule with filesystem_rules_client::check_workspace_trash_release in filesystem_rules::workspace_trash_keeps_original_record_scope
    let removed = workspace_trash_release(Presence::Absent);
    let reappeared = workspace_trash_release(Presence::Original);
    let successor = workspace_trash_release(Presence::Successor);
    assert(removed && !reappeared && successor);
}

pub fn check_workspace_trash_record_prefix(historical: bool) {
    let prefix = workspace_trash_record_prefix(historical);
    assert(historical ==> prefix == "historical-"); // checks workspace_trash_record_prefix_rule with filesystem_rules_client::check_workspace_trash_record_prefix in filesystem_rules::workspace_trash_keeps_original_record_scope
    assert(!historical ==> prefix == "");
    let history = workspace_trash_record_prefix(true);
    let current = workspace_trash_record_prefix(false);
    assert(history == "historical-" && current == "");
}

pub fn check_workspace_trash_move(current: Result<i32, (HomeIoKind, i32)>) {
    let action = workspace_trash_move(current);
    if let Err((kind, error)) = current {
        assert(!(kind is Missing) ==> action == Err(error)); // checks workspace_trash_move_rule with filesystem_rules_client::check_workspace_trash_move in filesystem_rules::workspace_trash_absence_is_the_only_io_fallback
    }
    assert(current matches Ok(value) ==> action == Ok(Some(value)));
    assert(current matches Err((kind, _)) && kind is Missing ==> action == Ok(None));
    let existing = workspace_trash_move::<_, i32>(Ok(9));
    let missing = workspace_trash_move::<i32, _>(Err((HomeIoKind::Missing, 8)));
    let unknown = workspace_trash_move::<i32, _>(Err((HomeIoKind::Other, 7)));
    assert(existing == Ok(Some(9)) && missing == Ok(None) && unknown == Err(7));
}

pub fn check_workspace_trash_relative(parts: &[PathPart<'_>]) {
    let allowed = workspace_trash_relative(parts);
    assert(parts@.len() > 0 && (parts@[0] matches PathPart::Normal(bytes) && bytes@ == b".trash"@) ==> !allowed); // checks workspace_trash_relative_rule with filesystem_rules_client::check_workspace_trash_relative in filesystem_rules::workspace_trash_requires_exact_native_identity
    let ordinary = workspace_trash_relative(&[PathPart::Root]);
    let base = workspace_trash_relative(&[]);
    assert(ordinary && base);
    let name: &[u8] = b".trash";
    let protected: &[PathPart<'_>] = &[PathPart::Normal(name), PathPart::Parent];
    assert(protected@.len() == 2 && protected@[0] == PathPart::Normal(name) && name@ == b".trash"@);
    let descendant = workspace_trash_relative(protected);
    assert(!descendant);
}

pub fn check_workspace_trash_mismatch(code: &[u8]) {
    let mismatch = workspace_trash_mismatch(code);
    assert(mismatch ==> code@ == b"workspace_incarnation_mismatch"@); // checks workspace_trash_mismatch_rule with filesystem_rules_client::check_workspace_trash_mismatch in filesystem_rules::workspace_trash_keeps_original_record_scope
    let code_name: &[u8] = b"workspace_incarnation_mismatch";
    let empty_code: &[u8] = &[];
    assert(code_name@.len() == 30 && empty_code@.len() == 0);
    assert(code_name@ == b"workspace_incarnation_mismatch"@);
    let exact = workspace_trash_mismatch(code_name);
    let empty = workspace_trash_mismatch(empty_code);
    assert(exact && !empty);
}

pub fn check_workspace_trash_after_rename(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    identity: Option<&str>, checkout: Option<(AgentFileEntryKind, u64, u64)>,
) {
    let action = workspace_trash_after_rename(kind, device, inode, current_device, current_inode, identity, checkout);
    assert(action is Restore ==> kind is Directory && device == current_device && inode == current_inode); // checks workspace_trash_after_rename_rule with filesystem_rules_client::check_workspace_trash_after_rename in filesystem_rules::workspace_trash_verified_move_after_rename
    assert(action is Restore ==> identity is Some);
    assert(action is Preserve && identity is Some ==> (checkout matches Some((kind, observed_dev, observed_inode))
        && kind is Directory && observed_dev == device && observed_inode == inode));
    let lost = workspace_trash_after_rename(AgentFileEntryKind::Directory, 1, 2, 1, 3, Some("old"), None);
    let restore = workspace_trash_after_rename(AgentFileEntryKind::Directory, 1, 2, 1, 2, Some("old"), None);
    let artifact = workspace_trash_after_rename(AgentFileEntryKind::Directory, 1, 2, 1, 2, None, None);
    assert(lost is Refuse && restore is Restore && artifact is Preserve);
}

pub fn check_workspace_trash_authorization(
    kind: AgentFileEntryKind, device: u64, inode: u64, current_device: u64, current_inode: u64,
    path: &[PathPart<'_>], reclaiming: &[PathPart<'_>],
) {
    let probe = workspace_trash_authorization(kind, device, inode, current_device, current_inode, path, reclaiming);
    assert(probe ==> path@.len() == reclaiming@.len()); // checks workspace_trash_authorization_rule with filesystem_rules_client::check_workspace_trash_authorization in filesystem_rules::workspace_trash_verified_move_after_rename
    assert(probe ==> kind is Directory && device == current_device && inode == current_inode);
    let root: &[PathPart<'_>] = &[PathPart::Root];
    assert(root@.len() == 1);
    let admitted = workspace_trash_authorization(AgentFileEntryKind::Directory, 1, 2, 1, 2, &[], &[]);
    let different = workspace_trash_authorization(AgentFileEntryKind::Directory, 1, 2, 1, 2, &[], root);
    assert(admitted && !different);
}


pub fn check_workspace_trash_release_order(held: i32, legacy: i32) {
    let paths = workspace_trash_release_order(held, legacy);
    assert(paths@[0] == held); // checks workspace_trash_release_order_rule with filesystem_rules_client::check_workspace_trash_release_order in filesystem_rules::workspace_trash_preserves_replay_and_release_order
    assert(paths@[1] == legacy);
    let ordered = workspace_trash_release_order(1, 2);
    assert(ordered@[0] == 1 && ordered@[1] == 2);
}

pub fn check_workspace_trash_replay_order(ready: i32, reclaiming: i32, legacy: Option<i32>) {
    let paths = workspace_trash_replay_order(ready, reclaiming, legacy);
    assert(paths@[0] == Some(ready) && paths@[1] == Some(reclaiming)); // checks workspace_trash_replay_order_rule with filesystem_rules_client::check_workspace_trash_replay_order in filesystem_rules::workspace_trash_preserves_replay_and_release_order
    assert(paths@[2] == legacy);
    let ordered = workspace_trash_replay_order(1, 2, Some(3));
    let only = workspace_trash_replay_order(1, 2, None);
    assert(ordered@[0] == Some(1) && ordered@[1] == Some(2) && ordered@[2] == Some(3) && only@[2] is None);
}

pub fn check_workspace_trash_resume(isolated: bool) {
    let resume = workspace_trash_resume(isolated);
    assert(resume == !isolated); // checks workspace_trash_resume_rule with filesystem_rules_client::check_workspace_trash_resume in filesystem_rules::workspace_trash_preserves_replay_and_release_order
    let pending = workspace_trash_resume(false);
    let complete = workspace_trash_resume(true);
    assert(pending && !complete);
}

pub fn check_workspace_unpublished(observed: Result<Presence, i32>) {
    let absent = workspace_unpublished(observed);
    assert(absent ==> (observed matches Ok(presence) && (presence is Absent || presence is Successor))); // checks workspace_unpublished_rule with filesystem_rules_client::check_workspace_unpublished in filesystem_rules::workspace_checkout_requires_affirmative_absence
    let missing = workspace_unpublished::<i32>(Ok(Presence::Absent));
    let occupied = workspace_unpublished::<i32>(Ok(Presence::Original));
    let unknown = workspace_unpublished(Err(5));
    assert(missing && !occupied && !unknown);
}

pub fn check_workspace_checkpoint_inode(checkpoint: Option<(u64, u64)>, inode: u64) {
    let binding = workspace_checkpoint_inode(checkpoint, inode);
    if let Some((_, original)) = checkpoint {
        assert(!(binding is Err) ==> original == inode); // checks workspace_checkpoint_inode_rule with filesystem_rules_client::check_workspace_checkpoint_inode in filesystem_rules::workspace_checkout_requires_affirmative_absence
    }
    let exact = workspace_checkpoint_inode(Some((3, 7)), 7);
    let wrong = workspace_checkpoint_inode(Some((3, 7)), 8);
    assert(exact == Ok(Some(3)) && wrong == Err(()));
}

pub fn check_workspace_staged_source(observed: Option<&[u8]>, saved: Option<&[u8]>) {
    let same = workspace_staged_source(observed, saved);
    assert(same ==> ((observed is None && saved is None) || (observed matches Some(value) && saved matches Some(target) && value@ == target@))); // checks workspace_staged_source_rule with filesystem_rules_client::check_workspace_staged_source in filesystem_rules::workspace_checkout_requires_affirmative_absence
    let neither = workspace_staged_source(None, None);
    let one = workspace_staged_source(Some(&[]), None);
    assert(neither && !one);
}

pub fn check_workspace_staging_publication(phase: WorkspaceStagingPhase) {
    let plan = workspace_staging_publication(phase);
    assert((plan is FinishSetup) == (phase is SetupDone)); // checks workspace_staging_publication_rule with filesystem_rules_client::check_workspace_staging_publication in filesystem_rules::workspace_staging_guards_publication
    let clone = workspace_staging_publication(WorkspaceStagingPhase::Cloned);
    let setup = workspace_staging_publication(WorkspaceStagingPhase::SetupDone);
    let published = workspace_staging_publication(WorkspaceStagingPhase::Published);
    assert(clone is Refuse && setup is FinishSetup && published is VerifyPublished);
}

pub fn check_workspace_staging_commit(value: &[u8]) {
    let valid = workspace_staging_commit(value);
    assert(valid ==> value@.len() == 40 || value@.len() == 64); // checks workspace_staging_commit_rule with filesystem_rules_client::check_workspace_staging_commit in filesystem_rules::workspace_staging_preserves_hex_and_receipt_coordinates
    assert(valid ==> forall|i: int| 0 <= i < value@.len() ==> cma_runtime::filesystem_rules::workspace_staging_hex(#[trigger] value@[i]));
    let empty = workspace_staging_commit(&[]);
    assert(!empty);
    assert(value@.len() == 40 && (forall|i: int| 0 <= i < 40 ==> (#[trigger] value@[i]) == b'F') ==> valid);
}

pub fn check_workspace_staging_phase(
    phase: WorkspaceStagingPhase, running: bool, total: usize,
    commands: &[WorkspaceStagingCommand<'_>],
) {
    let allowed = workspace_staging_phase(phase, running, total, commands);
    assert(allowed && !(phase is Cloned) ==> !running && commands@.len() == total); // checks workspace_staging_phase_rule with filesystem_rules_client::check_workspace_staging_phase in filesystem_rules::workspace_staging_guards_publication
    assert(allowed && (phase is Cloned) ==> commands@.len() == 0);
    assert(allowed && !(phase is Cloned) ==> forall|i: int| 0 <= i < commands@.len()
        ==> (#[trigger] commands@[i]).index == i && commands@[i].exit_code == 0);
    let empty = workspace_staging_phase(WorkspaceStagingPhase::Cloned, true, 9, &[]);
    let running = workspace_staging_phase(WorkspaceStagingPhase::Published, true, 0, &[]);
    assert(empty && !running);
}

pub fn check_workspace_staging_clear(observed: Option<Result<AgentFileEntryKind, (HomeIoKind, i32)>>) {
    let ghost sample = observed;
    let plan = workspace_staging_clear(observed);
    assert(sample is None ==> plan == Err(None)); // checks workspace_staging_clear_rule with filesystem_rules_client::check_workspace_staging_clear in filesystem_rules::workspace_staging_guards_publication
    assert(sample matches Some(Ok(kind)) ==> plan == Ok(Some(kind is Directory)));
    let link = workspace_staging_clear::<i32>(Some(Ok(AgentFileEntryKind::Symlink)));
    let directory = workspace_staging_clear::<i32>(Some(Ok(AgentFileEntryKind::Directory)));
    let writer = workspace_staging_clear::<i32>(None);
    assert(link == Ok(Some(false)) && directory == Ok(Some(true)) && writer == Err(None));
}


pub fn check_git_inherited_key(key: &[u8]) {
    proof { reveal_byteslit(b"GIT_"); reveal_byteslit(b"HTTPS_PROXY"); }
    let result = git_inherited_key(key);
    assert(result == !(key@.len() >= 4 && key@[0] == b'G' && key@[1] == b'I' && key@[2] == b'T' && key@[3] == b'_')); // checks git_inherited_key_rule with filesystem_rules_client::check_git_inherited_key in filesystem_rules::git_launcher_keeps_the_source_boundary
    let case_0 = git_inherited_key(b"GIT_");
    assert(case_0 == false);
    let case_1 = git_inherited_key(b"GIT");
    assert(case_1 == true);
    let lower: &[u8] = b"git_DIR";
    proof { reveal_byteslit(b"git_DIR"); }
    assert(lower@[0] == b'g');
    let case_2 = git_inherited_key(lower);
    assert(case_2 == true);
    let case_3 = git_inherited_key(b"HTTPS_PROXY");
    assert(case_3 == true);
}

pub fn check_git_source_config(local: bool) {
    let result = git_source_config(local);
    assert(result == if local { ("3", Some(("protocol.file.allow", "always"))) } else { ("2", None) }); // checks git_source_config_rule with filesystem_rules_client::check_git_source_config in filesystem_rules::git_launcher_keeps_the_source_boundary
    let case_0 = git_source_config(true);
    assert(case_0 == ("3", Some(("protocol.file.allow", "always"))));
    let case_1 = git_source_config(false);
    assert(case_1 == ("2", None));
}

pub fn check_git_retained_directory(observed: Result<bool, u8>) {
    let result = git_retained_directory(observed);
    assert(result == (observed == Ok(true))); // checks git_retained_directory_rule with filesystem_rules_client::check_git_retained_directory in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_retained_directory(Err(9u8));
    assert(case_0 == false);
}

pub fn check_git_deadline(checkout: bool) {
    let result = git_deadline(checkout);
    assert(result == if checkout { 600u64 } else { 120u64 }); // checks git_deadline_rule with filesystem_rules_client::check_git_deadline in filesystem_rules::git_launcher_keeps_the_source_boundary
    let case_0 = git_deadline(false);
    assert(case_0 == 120);
    let case_1 = git_deadline(true);
    assert(case_1 == 600);
}

pub fn check_git_output_chunk(current: usize, read: usize) {
    let result = git_output_chunk(current, read);
    assert((result is None) == (read == 0) && (result matches Some(n) ==> (n <= read && (current >= 65536 ==> n == 0) && (current < 65536 ==> n + current <= 65536)))); // checks git_output_chunk_rule with filesystem_rules_client::check_git_output_chunk in filesystem_rules::git_output_preserves_eof_and_diagnostics
    let case_0 = git_output_chunk(65535, 2);
    assert(case_0 == Some(1usize));
    let case_1 = git_output_chunk(65536, 1);
    assert(case_1 == Some(0usize));
    let case_2 = git_output_chunk(65536, 0);
    assert(case_2 == None);
}

pub fn check_git_output_character(value: char) {
    let result = git_output_character(value);
    assert(result == if (value as u32) < 32 || 126 < (value as u32) < 160 { ' ' } else { value }); // checks git_output_character_rule with filesystem_rules_client::check_git_output_character in filesystem_rules::git_output_preserves_eof_and_diagnostics
    let case_0 = git_output_character('\u{9f}');
    assert(case_0 == ' ');
    let case_1 = git_output_character('~');
    assert(case_1 == '~');
}

pub fn check_git_session_started(status: i32) {
    let result = git_session_started(status);
    assert(result == (status != -1)); // checks git_session_started_rule with filesystem_rules_client::check_git_session_started in filesystem_rules::git_sessions_target_only_a_recorded_positive_leader
    let case_0 = git_session_started(-1);
    assert(case_0 == false);
    let case_1 = git_session_started(1);
    assert(case_1 == true);
}

pub fn check_git_session_group(pid: Option<u32>) {
    let result = git_session_group(pid);
    assert(match pid { Some(p) if 1 <= p <= 2147483647 => result == Some((-(p as int)) as i32), _ => result == None }); // checks git_session_group_rule with filesystem_rules_client::check_git_session_group in filesystem_rules::git_sessions_target_only_a_recorded_positive_leader
    let case_0 = git_session_group(None);
    assert(case_0 == None);
    let case_1 = git_session_group(Some(0));
    assert(case_1 == None);
    let case_2 = git_session_group(Some(42));
    assert(case_2 == Some(-42i32));
    let case_3 = git_session_group(Some(2147483648));
    assert(case_3 == None);
}

pub fn check_git_exit(success: bool, stderr: &[u8]) {
    let result = git_exit(success, stderr);
    assert((result is FailureWithDiagnostic) == (!success && stderr@.len() > 0) && (result is Success) == success); // checks git_exit_rule with filesystem_rules_client::check_git_exit in filesystem_rules::git_output_preserves_eof_and_diagnostics
    let case_0 = git_exit(true, b"info");
    assert(case_0 is Success);
    let case_1 = git_exit(false, b"");
    assert(case_1 is Failure);
    let case_2 = git_exit(false, b"oops");
    assert(case_2 is FailureWithDiagnostic);
}

pub fn check_git_output_operation(join_failed: bool) {
    let result = git_output_operation(join_failed);
    assert(result == if join_failed { "join" } else { "read" }); // checks git_output_operation_rule with filesystem_rules_client::check_git_output_operation in filesystem_rules::git_output_preserves_eof_and_diagnostics
    let join = git_output_operation(true);
    let read = git_output_operation(false);
    assert(join == "join" && read == "read");
}

pub fn check_git_loose_selector(selector: &[u8]) {
    let result = git_loose_selector(selector);
    assert(((result is Head) == (selector@ == b"HEAD"@)) && (result is Object ==> selector@.len() == 40 || selector@.len() == 64) && (result is Branch ==> selector@.len() >= 11)); // checks git_loose_selector_rule with filesystem_rules_client::check_git_loose_selector in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_loose_selector(b"HEAD");
    assert(case_0 is Head);
    let case_1 = git_loose_selector(b"HEADx");
    assert(case_1 is Refuse);
    let case_2 = git_loose_selector(b"refs/heads/");
    assert(case_2 is Branch);
    let case_3 = git_loose_selector(b"refs/tags/");
    assert(case_3 is Refuse);
}

pub fn check_git_symbolic_ref(record: &[u8]) {
    let result = git_symbolic_ref(record);
    assert(result is Some ==> result == Some(5usize) && record@.len() >= 10); // checks git_symbolic_ref_rule with filesystem_rules_client::check_git_symbolic_ref in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_symbolic_ref(b"ref: refs/");
    assert(case_0 == Some(5usize));
    let case_1 = git_symbolic_ref(b"ref: HEAD");
    assert(case_1 == None);
}

pub fn check_git_loose_ref_limit() {
    let result = git_loose_ref_limit();
    assert(result == 4); // checks git_loose_ref_limit_rule with filesystem_rules_client::check_git_loose_ref_limit in filesystem_rules::git_loose_reference_preserves_scope
}

pub fn check_git_ref_components(parts: &[PathPart<'_>]) {
    let result = git_ref_components(parts);
    assert(result == (forall|i: int| 0 <= i < parts@.len() ==> (#[trigger] parts@[i]) is Normal)); // checks git_ref_components_rule with filesystem_rules_client::check_git_ref_components in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_ref_components(&[]);
    assert(case_0 == true);
    let case_1 = git_ref_components(&[PathPart::Parent]);
    assert(case_1 == false);
}

pub fn check_git_loose_file(regular: bool, size: u64) {
    let result = git_loose_file(regular, size);
    assert(result == if regular && size <= 256 { Some((256u64, 257u64)) } else { None }); // checks git_loose_file_rule with filesystem_rules_client::check_git_loose_file in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_loose_file(true, 256);
    assert(case_0 == Some((256u64, 257u64)));
    let case_1 = git_loose_file(true, 257);
    assert(case_1 == None);
    let case_2 = git_loose_file(false, 0);
    assert(case_2 == None);
}

pub fn check_git_object_header(read: Result<(), u8>, header: &[u8]) {
    let result = git_object_header(read, header);
    assert(result == (read is Ok && header@ == b"commit "@)); // checks git_object_header_rule with filesystem_rules_client::check_git_object_header in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_object_header(Err(7u8), b"commit ");
    assert(case_0 == false);
}

pub fn check_git_worktree_admin(link: &[u8]) {
    let result = git_worktree_admin(link);
    assert(result is Some ==> result == Some(8usize) && link@.len() >= 8); // checks git_worktree_admin_rule with filesystem_rules_client::check_git_worktree_admin in filesystem_rules::git_loose_reference_preserves_scope
    let case_0 = git_worktree_admin(b"gitdir: ");
    assert(case_0 == Some(8usize));
    let case_1 = git_worktree_admin(b"gitdir:");
    assert(case_1 == None);
}


pub fn check_worktree_relative_names(home: &[PathPart<'_>], candidate: &[PathPart<'_>]) {
    let names = worktree_relative_names(home, candidate);
    let ghost depth = home@.len() as int;
    assert(names is Some ==> candidate@.len() == depth + 3 && (match (candidate@[depth], candidate@[depth + 1], candidate@[depth + 2]) { (PathPart::Normal(first), PathPart::Normal(middle), PathPart::Normal(last)) => middle@ == b".worktrees"@ && names == Some((first, last)), _ => false })); // checks worktree_relative_names_rule with filesystem_rules_client::check_worktree_relative_names in filesystem_rules::worktree_names_require_the_exact_native_layout
    if let Some(_) = names {
        assert(path_window(candidate@, 0, home@, 0, depth));
        assert forall|i: int| 0 <= i < depth implies
            path_part_matches(#[trigger] candidate@[i], #[trigger] home@[i]) by {
            assert(candidate@[0 + i] == candidate@[i] && home@[0 + i] == home@[i]);
        };
    }
    let first: &[u8] = b"project";
    let middle: &[u8] = b".worktrees";
    let last: &[u8] = b"agent";
    let path: &[PathPart<'_>] = &[PathPart::Normal(first), PathPart::Normal(middle), PathPart::Normal(last)];
    assert(path@.len() == 3 && path@[0] == PathPart::Normal(first) && path@[1] == PathPart::Normal(middle) && path@[2] == PathPart::Normal(last));
    let accepted = worktree_relative_names(&[], path);
    let rejected = worktree_relative_names(&[PathPart::Root], path);
    assert(accepted == Some((first, last)) && rejected is None);
}

pub fn check_worktree_base(staged: bool, base: &[u8]) {
    let route = worktree_base(staged, base);
    assert((route is ResolveAndCheckBranch) == !staged); // checks worktree_base_rule with filesystem_rules_client::check_worktree_base in filesystem_rules::worktree_names_require_the_exact_native_layout
    assert((route is Resolved) == (staged && (base@.len() == 40 || base@.len() == 64)
        && forall|i: int| 0 <= i < base@.len() ==> {
            let byte = #[trigger] base@[i];
            b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
        }));
    let ordinary = worktree_base(false, b"HEAD");
    let staged = worktree_base(true, b"HEAD");
    assert(ordinary is ResolveAndCheckBranch && staged is ResolveStaged);
}

pub fn check_worktree_regular_file(observed: Result<AgentFileEntryKind, (HomeIoKind, i32)>) {
    let regular = worktree_regular_file(observed);
    assert(observed matches Ok(kind) ==> regular == Ok(kind is Regular)); // checks worktree_regular_file_rule with filesystem_rules_client::check_worktree_regular_file in filesystem_rules::worktree_link_requires_native_regular_evidence
    assert(observed matches Err((kind, error)) ==> regular == if kind is Missing { Ok(false) } else { Err(error) });
    let file = worktree_regular_file::<i32>(Ok(AgentFileEntryKind::Regular));
    let link = worktree_regular_file::<i32>(Ok(AgentFileEntryKind::Symlink));
    let missing = worktree_regular_file(Err((HomeIoKind::Missing, 3i32)));
    let failed = worktree_regular_file(Err((HomeIoKind::Other, 4i32)));
    assert(file == Ok(true) && link == Ok(false) && missing == Ok(false) && failed == Err(4));
}

pub fn check_worktree_reservation(observed: Result<u8, u16>) {
    let route = worktree_reservation(observed);
    assert(observed matches Err(error) ==> route == WorktreeReservation::InspectExisting(error)); // checks worktree_reservation_rule with filesystem_rules_client::check_worktree_reservation in filesystem_rules::worktree_retry_retains_the_first_failure_and_staging_scope
    assert((route is Reserved) == (observed is Ok));
    let reserved = worktree_reservation::<u8, u16>(Ok(3));
    let failed = worktree_reservation::<u8, u16>(Err(7));
    assert(reserved is Reserved && failed == WorktreeReservation::InspectExisting(7));
}

pub fn check_worktree_retry_reference(observed: Result<bool, i32>, prior: i32) {
    let result = worktree_retry_reference(observed, prior);
    assert(observed == Ok(false) ==> result == Err(prior)); // checks worktree_retry_reference_rule with filesystem_rules_client::check_worktree_retry_reference in filesystem_rules::worktree_retry_retains_the_first_failure_and_staging_scope
    assert(observed == Ok(true) ==> result == Ok(()));
    assert(observed matches Err(error) ==> result == Err(error));
    let present = worktree_retry_reference(Ok(true), 5i32);
    let missing = worktree_retry_reference(Ok(false), 5i32);
    let failed = worktree_retry_reference(Err(6i32), 5i32);
    assert(present == Ok(()) && missing == Err(5) && failed == Err(6));
}

pub fn check_worktree_checkout(staged: bool, observed: Result<u8, u16>) {
    let result = worktree_checkout(staged, observed);
    assert(observed matches Err(error) ==> result == Err((!staged, error))); // checks worktree_checkout_rule with filesystem_rules_client::check_worktree_checkout in filesystem_rules::worktree_retry_retains_the_first_failure_and_staging_scope
    assert(observed matches Ok(output) ==> result == Ok(output));
    let staged = worktree_checkout::<u8, u16>(true, Err(5));
    let direct = worktree_checkout::<u8, u16>(false, Err(6));
    let success = worktree_checkout::<u8, u16>(true, Ok(1));
    assert(staged == Err((false, 5)) && direct == Err((true, 6)) && success == Ok(1));
}


pub fn check_snapshot_export_arguments(count: usize) {
    let accepted = snapshot_export_arguments(count);
    assert(accepted == (count == 2)); // checks snapshot_export_arguments_rule with filesystem_rules_client::check_snapshot_export_arguments in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    let exact = snapshot_export_arguments(2);
    let missing = snapshot_export_arguments(1);
    let extra = snapshot_export_arguments(3);
    assert(exact && !missing && !extra);
}

proof fn snapshot_export_reject_prefix_at(path: Seq<PathPart<'_>>, root: Seq<PathPart<'_>>, i: int)
    requires
        0 <= i < root.len(),
        !path_part_matches(path[i], root[i]),
    ensures !path_window(path, 0, root, 0, root.len() as int),
{
    if path_window(path, 0, root, 0, root.len() as int) {
        assert(path_part_matches(path[0 + i], root[0 + i]));
    }
}

pub fn check_snapshot_export_separate(source: &[PathPart<'_>], output: &[PathPart<'_>]) {
    let separate = snapshot_export_separate(source, output);
    assert(separate ==> !path_window(source@, 0, output@, 0, output@.len() as int)); // checks snapshot_export_separate_rule with filesystem_rules_client::check_snapshot_export_separate in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    assert(separate ==> !path_window(output@, 0, source@, 0, source@.len() as int));
    let root: &[PathPart<'_>] = &[PathPart::Root];
    let relative: &[PathPart<'_>] = &[PathPart::Current];
    assert(root@ =~= seq![PathPart::Root] && relative@ =~= seq![PathPart::Current]);
    assert(!path_part_matches(root@[0], relative@[0]));
    assert(!path_part_matches(relative@[0], root@[0]));
    proof {
        snapshot_export_reject_prefix_at(root@, relative@, 0);
        snapshot_export_reject_prefix_at(relative@, root@, 0);
    }
    assert forall|i: int| 0 <= i < root@.len() implies
        path_part_matches(#[trigger] root@[i], root@[i]) by {
        assert(i == 0);
    };
    let disjoint = snapshot_export_separate(root, relative);
    let same = snapshot_export_separate(root, root);
    assert(disjoint && !same);
}

pub fn check_snapshot_export_mount(role: SnapshotExportMount, read_only: bool) {
    let accepted = snapshot_export_mount(role, read_only);
    assert(role is Output ==> accepted == !read_only); // checks snapshot_export_mount_rule with filesystem_rules_client::check_snapshot_export_mount in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    assert(role is Source ==> accepted == read_only);
    let source = snapshot_export_mount(SnapshotExportMount::Source, true);
    let frozen_output = snapshot_export_mount(SnapshotExportMount::Output, true);
    assert(source && !frozen_output);
}

pub fn check_snapshot_export_source(source: (&[u8], u64), request: (&[u8], u64)) {
    let accepted = snapshot_export_source(source, request);
    assert(accepted == (source.0@ == request.0@ && source.1 == request.1)); // checks snapshot_export_source_rule with filesystem_rules_client::check_snapshot_export_source in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    let exact = snapshot_export_source((b"a", 1), (b"a", 1));
    let stale = snapshot_export_source((b"a", 1), (b"a", 2));
    assert(exact && !stale);
}

pub fn check_snapshot_export_home(actual: Option<&[u8]>, requested: &[u8]) {
    let accepted = snapshot_export_home(actual, requested);
    assert(accepted == (actual matches Some(identity) && identity@ == requested@)); // checks snapshot_export_home_rule with filesystem_rules_client::check_snapshot_export_home in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    let exact = snapshot_export_home(Some(b"home"), b"home");
    let missing = snapshot_export_home(None, b"home");
    assert(exact && !missing);
}

pub fn check_snapshot_export_slot(directory: bool, symlink: bool, count: usize, limit: usize) {
    let allowed = snapshot_export_slot(directory, symlink, count, limit);
    assert(allowed == (directory && !symlink && count < limit)); // checks snapshot_export_slot_rule with filesystem_rules_client::check_snapshot_export_slot in filesystem_rules::snapshot_export_custody_requires_native_slot_evidence
    let last = snapshot_export_slot(true, false, 255, 256);
    let extra = snapshot_export_slot(true, false, 256, 256);
    let linked = snapshot_export_slot(true, true, 0, 256);
    assert(last && !extra && !linked);
}

pub fn check_snapshot_export_open(observation: Result<u8, (HomeIoKind, u16)>) {
    let opened = snapshot_export_open(observation);
    assert(match observation { Err((kind, error)) if !(kind is Missing) => opened == Err(error), _ => true }); // checks snapshot_export_open_rule with filesystem_rules_client::check_snapshot_export_open in filesystem_rules::snapshot_export_custody_preserves_io_outcomes
    assert(match observation { Err((kind, _)) if kind is Missing => opened == Ok(None), _ => true });
    assert(observation matches Ok(handle) ==> opened == Ok(Some(handle)));
    let present = snapshot_export_open::<u8, u16>(Ok(8));
    let missing = snapshot_export_open::<u8, u16>(Err((HomeIoKind::Missing, 9)));
    let denied = snapshot_export_open::<u8, u16>(Err((HomeIoKind::Other, 10)));
    assert(present == Ok(Some(8)) && missing == Ok(None) && denied == Err(10));
}

pub fn check_snapshot_export_link(observation: Result<(), (HomeIoKind, u16)>) {
    let route = snapshot_export_link(observation);
    assert(match observation { Err((kind, error)) if !(kind is Occupied) => route == Err(error), _ => true }); // checks snapshot_export_link_rule with filesystem_rules_client::check_snapshot_export_link in filesystem_rules::snapshot_export_custody_preserves_io_outcomes
    assert(match observation { Err((kind, error)) if kind is Occupied => route == Ok(Some(error)), _ => true });
    assert(observation is Ok ==> route == Ok(None));
    let linked = snapshot_export_link::<u16>(Ok(()));
    let collision = snapshot_export_link(Err((HomeIoKind::Occupied, 8u16)));
    let failure = snapshot_export_link(Err((HomeIoKind::Missing, 9u16)));
    assert(linked == Ok(None) && collision == Ok(Some(8)) && failure == Err(9));
}

pub fn check_snapshot_export_read_only(flags: u64, mask: u64) {
    let flag_set = snapshot_export_read_only(flags, mask);
    assert(flag_set == (flags & mask != 0)); // checks snapshot_export_read_only_rule with filesystem_rules_client::check_snapshot_export_read_only in filesystem_rules::snapshot_export_custody_binds_the_source_mounts
    let locked = snapshot_export_read_only(3, 1);
    let other = snapshot_export_read_only(2, 1);
    assert((3u64 & 1u64) != 0 && (2u64 & 1u64) == 0) by (bit_vector);
    assert(locked && !other);
}

fn snapshot_export_test_record_equal(left: &u16, right: &u16) -> (equal: bool)
    ensures equal == (*left == *right)
{
    *left == *right
}

pub fn check_snapshot_export_record(observed: Option<&u16>, requested: &u16) {
    let action = snapshot_export_record(observed, requested, snapshot_export_test_record_equal);
    assert((action is Replay) == (observed matches Some(value) && *value == *requested)); // checks snapshot_export_record_rule with filesystem_rules_client::check_snapshot_export_record in filesystem_rules::snapshot_export_custody_preserves_io_outcomes
    assert((action is Publish) == (observed is None));
    assert(match observed { Some(value) => (action is Refuse) == (*value != *requested), None => true });
    let original = 1u16;
    let changed = 2u16;
    let new = snapshot_export_record(None, &original, snapshot_export_test_record_equal);
    let same = snapshot_export_record(Some(&original), &original, snapshot_export_test_record_equal);
    let other = snapshot_export_record(Some(&changed), &original, snapshot_export_test_record_equal);
    assert(new is Publish && same is Replay && other is Refuse);
}

}
