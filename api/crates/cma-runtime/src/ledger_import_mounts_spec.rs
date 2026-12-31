use crate::enforcement::same_bytes;
use crate::ledger_import_isolation::isolation_ancestor_rule;

verus! {

pub open spec fn mount_root_view_rule(
    root: (u64, u64), root_mount: u64, output_device: u64, output_mount: u64,
    ancestors: Seq<(u64, u64)>, separate: bool,
) -> bool {
    separate <==> {
        &&& root.0 == output_device ==> root_mount == output_mount
        &&& !isolation_ancestor_rule(ancestors, root, true)
    }
}

pub open spec fn mount_topology_header(before: MountTopology<'_>, after: MountTopology<'_>) -> bool {
    &&& same_bytes(before.text@, after.text@)
    &&& before.output_mount == after.output_mount
    &&& before.root_mounts@.len() == after.root_mounts@.len()
    &&& before.ancestors@.len() == after.ancestors@.len()
}

pub open spec fn mount_topology_rule(
    before: MountTopology<'_>, after: MountTopology<'_>, matched: bool,
) -> bool {
    matched <==> {
        &&& same_bytes(before.text@, after.text@)
        &&& before.output_mount == after.output_mount
        &&& before.root_mounts@ == after.root_mounts@
        &&& before.ancestors@ == after.ancestors@
    }
}

pub open spec fn mount_attempt_rule(attempt: usize, allowed: bool) -> bool {
    allowed <==> attempt <= 2
}

pub open spec fn mount_count_rule(lines: usize, allowed: bool) -> bool {
    allowed <==> lines <= 4096
}

pub open spec fn mount_fields_rule(fields: usize, present: bool) -> bool {
    present <==> fields == 6
}

pub open spec fn mount_probe_rule(probe: u64) -> bool {
    probe as int == 1 + 1_048_576
}

pub open spec fn mount_bytes_rule(bytes: usize, allowed: bool) -> bool {
    allowed <==> bytes <= 1_048_576
}

pub open spec fn mount_id_mask_rule(observed: u32, requested: u32, supported: bool) -> bool {
    supported <==> (observed & requested) > 0
}

pub open spec fn mount_line_rule(
    devices: Seq<(u32, u32)>, device: (u32, u32), root: Seq<u8>, output: (u32, u32),
    plan: MountLine,
) -> bool {
    let alias = !same_bytes(root, b"/"@)
        && (exists|i: int| 0 <= i < devices.len() && #[trigger] devices[i] == device);
    &&& (plan is SubtreeAlias <==> alias)
    &&& (plan is InspectOutput <==> !alias && device == output)
    &&& (plan is Ignore <==> !alias && device != output)
}

pub open spec fn mount_nested_root_rule(
    ancestors: Seq<(u64, u64)>, root: (u64, u64), found: bool,
) -> bool {
    found <==> exists|i: int| 1 <= i < ancestors.len() && #[trigger] ancestors[i] == root
}

pub open spec fn mount_octal_byte(digits: Seq<u8>, byte: u8) -> bool {
    &&& digits.len() == 3
    &&& 48 <= digits[0] <= 55 && 48 <= digits[1] <= 55 && 48 <= digits[2] <= 55
    &&& byte as int == 64 * (digits[0] as int - 48)
        + 8 * (digits[1] as int - 48) + (digits[2] as int - 48)
}

pub open spec fn mount_escape_rule(digits: Seq<u8>, decoded: Option<u8>) -> bool {
    &&& (decoded == Some(32u8) <==> mount_octal_byte(digits, 32))
    &&& (decoded == Some(9u8) <==> mount_octal_byte(digits, 9))
    &&& (decoded == Some(10u8) <==> mount_octal_byte(digits, 10))
    &&& (decoded == Some(92u8) <==> mount_octal_byte(digits, 92))
    &&& (decoded.is_none() <==> !mount_octal_byte(digits, 32)
        && !mount_octal_byte(digits, 9) && !mount_octal_byte(digits, 10)
        && !mount_octal_byte(digits, 92))
}

pub open spec fn mount_path_step_rule(bytes: Seq<u8>, step: Option<(u8, usize)>) -> bool {
    let ordinary = 0 < bytes.len() && bytes[0] != 92;
    let escape = 4 <= bytes.len() && bytes[0] == 92;
    &&& (ordinary ==> step == Some((bytes[0], 1usize)))
    &&& (escape ==> mount_escape_rule(
        bytes.subrange(1, 4), if step.is_some() { Some(step.unwrap().0) } else { None },
    ))
    &&& (step.is_some() && !ordinary ==> escape && step.unwrap().1 == 4)
}

}
