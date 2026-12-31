//! Bind migration mount inspection to the exact directory and topology observations.

use crate::enforcement::exact_bytes;
use crate::ledger_import_isolation::isolation_has_ancestor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_mounts_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MountTopology<'a> {
    pub text: &'a [u8],
    pub output_mount: u64,
    pub root_mounts: &'a [u64],
    pub ancestors: &'a [(u64, u64)],
}

// Rule — A relevant root must share the output view and stay outside its ancestry.
#[cfg_attr(verus_keep_ghost, verus_spec(separate =>
    ensures mount_root_view_rule(root, root_mount, output_device, output_mount, ancestors@, separate),
))]
pub fn mount_root_view_separate(
    root: (u64, u64),
    root_mount: u64,
    output_device: u64,
    output_mount: u64,
    ancestors: &[(u64, u64)],
) -> bool {
    (root.0 != output_device || root_mount == output_mount)
        && !isolation_has_ancestor(ancestors, root)
}

// Rule — Reuse the inspection only when all observed topology fields match.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures mount_topology_rule(before, after, matches),
))]
pub fn mount_topology_matches(before: MountTopology<'_>, after: MountTopology<'_>) -> bool {
    if !exact_bytes(before.text, after.text)
        || before.output_mount != after.output_mount
        || before.root_mounts.len() != after.root_mounts.len()
        || before.ancestors.len() != after.ancestors.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            mount_topology_header(before, after),
            index <= before.root_mounts@.len(),
            forall|i: int| 0 <= i < index ==>
                #[trigger] before.root_mounts@[i] == #[trigger] after.root_mounts@[i],
        decreases before.root_mounts@.len() - index,
    ))]
    while index < before.root_mounts.len() {
        if before.root_mounts[index] != after.root_mounts[index] {
            return false;
        }
        index += 1;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(before.root_mounts@ =~= after.root_mounts@);
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            mount_topology_header(before, after),
            before.root_mounts@ == after.root_mounts@,
            index <= before.ancestors@.len(),
            forall|i: int| 0 <= i < index ==>
                #[trigger] before.ancestors@[i] == #[trigger] after.ancestors@[i],
        decreases before.ancestors@.len() - index,
    ))]
    while index < before.ancestors.len() {
        if before.ancestors[index] != after.ancestors[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(before.ancestors@ =~= after.ancestors@);
    }
    true
}

// Rule — Stop after three observations that changed during inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures mount_attempt_rule(attempt, allowed),
))]
pub fn mount_can_observe(attempt: usize) -> bool {
    attempt < 3
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountLine {
    SubtreeAlias,
    InspectOutput,
    Ignore,
}

// Rule — Bound the original mount table before processing its first row.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures mount_count_rule(lines, allowed),
))]
pub fn mount_count_allowed(lines: usize) -> bool {
    lines <= 4096
}

// Rule — A mount-table record must supply all six fields used by the parser.
#[cfg_attr(verus_keep_ghost, verus_spec(present =>
    ensures mount_fields_rule(fields, present),
))]
pub fn mount_fields_present(fields: usize) -> bool {
    fields == 6
}

// Rule — Preserve the extra-byte probe used to detect an oversized mount table.
#[cfg_attr(verus_keep_ghost, verus_spec(probe =>
    ensures mount_probe_rule(probe),
))]
pub fn mount_byte_probe() -> u64 {
    1024 * 1024 + 1
}

// Rule — Refuse mountinfo above the original one-mebibyte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures mount_bytes_rule(bytes, allowed),
))]
pub fn mount_bytes_allowed(bytes: usize) -> bool {
    bytes <= 1024 * 1024
}

// Rule — Only route a reported mount ID when its requested bit was supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(supported =>
    ensures mount_id_mask_rule(observed, requested, supported),
))]
pub fn mount_id_supported(observed: u32, requested: u32) -> bool {
    observed & requested != 0
}

// Rule — Relevant subtree aliases take precedence over output-device inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures mount_line_rule(devices@, device, root@, output, plan),
))]
pub fn mount_line(
    devices: &[(u32, u32)],
    device: (u32, u32),
    root: &[u8],
    output: (u32, u32),
) -> MountLine {
    if !exact_bytes(root, b"/") {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= devices@.len(),
                !same_bytes(root@, b"/"@),
                forall|i: int| 0 <= i < index ==> #[trigger] devices@[i] != device,
            decreases devices@.len() - index,
        ))]
        while index < devices.len() {
            if devices[index] == device {
                return MountLine::SubtreeAlias;
            }
            index += 1;
        }
    }
    if device == output {
        MountLine::InspectOutput
    } else {
        MountLine::Ignore
    }
}

// Rule — Skip the mountpoint itself when comparing its ancestry to a protected root.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures mount_nested_root_rule(ancestors@, root, found),
))]
pub fn mount_nested_in_root(ancestors: &[(u64, u64)], root: (u64, u64)) -> bool {
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index <= ancestors@.len() + 1,
            forall|i: int| 1 <= i < index && i < ancestors@.len() ==>
                #[trigger] ancestors@[i] != root,
        decreases ancestors@.len() - index,
    ))]
    while index < ancestors.len() {
        if ancestors[index] == root {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Decode only the four three-byte escapes defined by proc mountinfo.
#[cfg_attr(verus_keep_ghost, verus_spec(decoded =>
    ensures mount_escape_rule(digits@, decoded),
))]
pub fn mount_escape(digits: &[u8]) -> Option<u8> {
    if digits.len() != 3 {
        return None;
    }
    match (digits[0], digits[1], digits[2]) {
        (b'0', b'4', b'0') => Some(b' '),
        (b'0', b'1', b'1') => Some(b'\t'),
        (b'0', b'1', b'2') => Some(b'\n'),
        (b'1', b'3', b'4') => Some(b'\\'),
        _ => None,
    }
}

// Rule — Copy one ordinary path byte or decode one complete proc escape.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures mount_path_step_rule(bytes@, step),
))]
pub fn mount_path_step(bytes: &[u8]) -> Option<(u8, usize)> {
    if bytes.is_empty() {
        return None;
    }
    if bytes[0] != b'\\' {
        return Some((bytes[0], 1));
    }
    if bytes.len() < 4 {
        return None;
    }
    let (_, suffix) = bytes.split_at(1);
    let (digits, _) = suffix.split_at(3);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(digits@ =~= bytes@.subrange(1, 4));
    }
    match mount_escape(digits) {
        Some(byte) => Some((byte, 4)),
        None => None,
    }
}
