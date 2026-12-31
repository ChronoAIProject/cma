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

}
