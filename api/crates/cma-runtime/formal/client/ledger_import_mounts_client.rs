use cma_runtime::ledger_import_mounts::{
    MountTopology, mount_byte_probe, mount_bytes_allowed, mount_can_observe, mount_count_allowed,
    mount_escape, mount_fields_present, mount_id_supported, mount_line, mount_nested_in_root,
    mount_path_step,
    mount_root_view_separate, mount_topology_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_mount_root_view() {
    let empty: &[(u64, u64)] = &[];
    assert(empty@.len() == 0);
    let same_view = mount_root_view_separate((1, 2), 4, 1, 4, empty);
    let other_view = mount_root_view_separate((1, 2), 5, 1, 4, empty);
    let unrelated_device = mount_root_view_separate((1, 2), 5, 2, 4, empty);
    assert(same_view && !other_view && unrelated_device); // checks mount_root_view_rule with ledger_import_mounts_client::check_mount_root_view in ledger_import_mounts::same_device_requires_the_same_mount_and_no_protected_ancestor

    let linked: &[(u64, u64)] = &[(1u64, 2u64)];
    assert(linked@ =~= seq![(1u64, 2u64)]);
    assert(exists|i: int| 0 <= i < linked@.len() && #[trigger] linked@[i] == (1u64, 2u64)) by {
        assert(linked@[0] == (1u64, 2u64));
    }
    let overlapping = mount_root_view_separate((1, 2), 4, 1, 4, linked);
    assert(!overlapping);
}

pub fn check_mount_topology() {
    let ids: &[u64] = &[4];
    let ancestry: &[(u64, u64)] = &[(1u64, 2u64)];
    let replaced: &[(u64, u64)] = &[(1u64, 3u64)];
    assert(ids@ =~= seq![4u64]);
    assert(ancestry@ =~= seq![(1u64, 2u64)]);
    assert(replaced@ =~= seq![(1u64, 3u64)]);
    let text: &[u8] = b"mount";
    let before = MountTopology { text, output_mount: 4, root_mounts: ids, ancestors: ancestry };
    let same = MountTopology { text, output_mount: 4, root_mounts: ids, ancestors: ancestry };
    let changed = MountTopology { text, output_mount: 4, root_mounts: ids, ancestors: replaced };
    let exact = mount_topology_matches(before, same);
    let before = MountTopology { text, output_mount: 4, root_mounts: ids, ancestors: ancestry };
    let different_inode = mount_topology_matches(before, changed);
    assert(exact && !different_inode); // checks mount_topology_rule with ledger_import_mounts_client::check_mount_topology in ledger_import_mounts::stability_binds_the_native_text_mounts_and_directory_ancestry
}

pub fn check_mount_attempt() {
    let last = mount_can_observe(2);
    let refused = mount_can_observe(3);
    assert(last && !refused); // checks mount_attempt_rule with ledger_import_mounts_client::check_mount_attempt in ledger_import_mounts::attempts_are_bounded_to_three_inspections
}

pub fn check_mount_count() {
    let exact = mount_count_allowed(4096);
    let large = mount_count_allowed(4097);
    assert(exact && !large); // checks mount_count_rule with ledger_import_mounts_client::check_mount_count in ledger_import_mounts::mount_table_allows_exactly_4096_rows
}

pub fn check_mount_fields() {
    let exact = mount_fields_present(6);
    let few = mount_fields_present(5);
    assert(exact && !few); // checks mount_fields_rule with ledger_import_mounts_client::check_mount_fields in ledger_import_mounts::mount_row_requires_all_six_selected_fields
}

pub fn check_mount_probe() {
    let bytes = mount_byte_probe();
    assert(bytes == 1_048_577); // checks mount_probe_rule with ledger_import_mounts_client::check_mount_probe in ledger_import_mounts::mount_probe_reads_an_extra_byte
}

pub fn check_mount_bytes() {
    let exact = mount_bytes_allowed(1_048_576);
    let large = mount_bytes_allowed(1_048_577);
    assert(exact && !large); // checks mount_bytes_rule with ledger_import_mounts_client::check_mount_bytes in ledger_import_mounts::mount_bytes_refuse_after_the_inclusive_limit
}

pub fn check_mount_id_mask() {
    assert((0x1050u32 & 0x1000u32) == 0x1000u32) by (bit_vector);
    assert((0x0050u32 & 0x1000u32) == 0) by (bit_vector);
    let supported = mount_id_supported(0x1050, 0x1000);
    let absent = mount_id_supported(0x0050, 0x1000);
    assert(supported && !absent); // checks mount_id_mask_rule with ledger_import_mounts_client::check_mount_id_mask in ledger_import_mounts::mount_id_requires_its_requested_bit
}

pub fn check_mount_line() {
    let devices: &[(u32, u32)] = &[(1u32, 2u32)];
    assert(devices@ =~= seq![(1u32, 2u32)]);
    assert(exists|i: int| 0 <= i < devices@.len() && #[trigger] devices@[i] == (1u32, 2u32)) by {
        assert(devices@[0] == (1u32, 2u32));
    }
    let alias = mount_line(devices, (1, 2), b"//", (1, 2));
    let output = mount_line(devices, (1, 2), b"/", (1, 2));
    assert(alias is SubtreeAlias && output is InspectOutput); // checks mount_line_rule with ledger_import_mounts_client::check_mount_line in ledger_import_mounts::subtree_alias_takes_precedence_over_output_device
    let unrelated = mount_line(devices, (1, 3), b"//", (1, 2));
    assert(unrelated is Ignore);
}

pub fn check_mount_nested_root() {
    let ancestry: &[(u64, u64)] = &[(1u64, 2u64), (3u64, 4u64)];
    assert(ancestry@ =~= seq![(1u64, 2u64), (3u64, 4u64)]);
    assert(exists|i: int| 1 <= i < ancestry@.len() && #[trigger] ancestry@[i] == (3u64, 4u64)) by {
        assert(ancestry@[1] == (3u64, 4u64));
    }
    let mountpoint = mount_nested_in_root(ancestry, (1, 2));
    let parent = mount_nested_in_root(ancestry, (3, 4));
    assert(!mountpoint && parent); // checks mount_nested_root_rule with ledger_import_mounts_client::check_mount_nested_root in ledger_import_mounts::nested_mount_starts_at_the_parent_and_matches_the_whole_identity
}

pub fn check_mount_escape() {
    let space: &[u8] = &[48u8, 52u8, 48u8];
    let newline: &[u8] = &[48u8, 49u8, 50u8];
    let short: &[u8] = b"04";
    assert(space@ =~= seq![48u8, 52u8, 48u8]);
    assert(newline@ =~= seq![48u8, 49u8, 50u8]);
    assert(short@.len() == 2);
    let ordinary = mount_escape(space);
    let line = mount_escape(newline);
    let refused = mount_escape(short);
    assert(ordinary == Some(32) && line == Some(10) && refused.is_none()); // checks mount_escape_rule with ledger_import_mounts_client::check_mount_escape in ledger_import_mounts::mount_escape_accepts_exactly_the_four_proc_encodings
}

pub fn check_mount_path_step() {
    let ordinary: &[u8] = &[120u8, 32u8];
    let escape: &[u8] = &[92u8, 48u8, 52u8, 48u8, 120u8];
    let short: &[u8] = &[92u8, 48u8, 52u8];
    assert(ordinary@ =~= seq![120u8, 32u8]);
    assert(escape@ =~= seq![92u8, 48u8, 52u8, 48u8, 120u8]);
    assert(short@ =~= seq![92u8, 48u8, 52u8]);
    assert(escape@.subrange(1, 4) =~= seq![48u8, 52u8, 48u8]);
    let next = mount_path_step(ordinary);
    let decoded = mount_path_step(escape);
    let refused = mount_path_step(short);
    assert(next == Some((120u8, 1usize)) && decoded == Some((32u8, 4usize)) && refused.is_none()); // checks mount_path_step_rule with ledger_import_mounts_client::check_mount_path_step in ledger_import_mounts::mount_path_step_preserves_raw_bytes_and_consumes_exactly_one_escape
}

}
