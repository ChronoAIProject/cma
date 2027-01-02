//! Bounded, read-only inventory intake and publication authority.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_driver_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const INVENTORY_COMMAND_FLAG: &str = "--turn-budget-inventory";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryLimits {
    pub page_size: u32,
    pub rows: usize,
    pub pages: usize,
    pub source_bytes: usize,
    pub output_bytes: usize,
    pub timeout_ns: u128,
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures inventory_limits_admitted_rule(limits, admitted)))]
pub fn inventory_limits_admitted(limits: &InventoryLimits) -> bool {
    limits.page_size != 0 && limits.page_size <= 128
        && limits.rows <= 100_000 && limits.pages <= 4_096
        && limits.source_bytes <= 64 * 1024 * 1024 && limits.output_bytes <= 16 * 1024 * 1024
        && limits.timeout_ns <= 60_000_000_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(path => ensures inventory_destination_argument_rule(arguments@, path)))]
pub fn inventory_destination_argument<'a>(arguments: &[&'a str]) -> Option<&'a str> {
    if arguments.len() != 2 || arguments[0] != INVENTORY_COMMAND_FLAG {
        return None;
    }
    Some(arguments[1])
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryFileIdentity {
    pub device: u64,
    pub inode: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryPublishedFile {
    pub regular: bool,
    pub mode: u32,
    pub links: u64,
    pub identity: InventoryFileIdentity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures inventory_reopened_file_rule(before, opened, accepted)))]
pub fn inventory_reopened_file(before: &InventoryPublishedFile, opened: &InventoryFileIdentity) -> bool {
    before.regular && before.mode % 512 == 384 && before.links == 1
        && before.identity.device == opened.device && before.identity.inode == opened.inode
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures inventory_scope_matches_rule(initial, current, accepted)))]
pub fn inventory_scope_matches(initial: &str, current: &str) -> bool {
    initial == current
}

#[cfg_attr(verus_keep_ghost, verus_spec(count => ensures inventory_unresolved_count_rule(selected, settled, count)))]
pub fn inventory_unresolved_count(selected: usize, settled: usize) -> Option<usize> {
    selected.checked_sub(settled)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches_flag => ensures
    inventory_command_prefix_rule(bytes@, prefix@, matches_flag)
))]
pub fn inventory_command_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len() <= bytes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!inventory_has_command_prefix(bytes@, prefix@)) by {
                    if inventory_has_command_prefix(bytes@, prefix@) {
                        assert(bytes@[index as int] == prefix@[index as int]);
                    }
                }
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures
    inventory_command_selected_rule(arguments@, prefix@, selected)
))]
pub fn inventory_command_selected(arguments: &[&[u8]], prefix: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= arguments.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] inventory_has_command_prefix(arguments@[i]@, prefix@),
        decreases arguments.len() - index
    ))]
    while index < arguments.len() {
        if inventory_command_prefix(arguments[index], prefix) {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryDestination {
    Refuse,
    CheckTarget,
    Create,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    inventory_destination_plan_rule(canonical, absent, action)
))]
pub fn inventory_destination_plan(canonical: bool, absent: Option<bool>) -> InventoryDestination {
    if !canonical {
        return InventoryDestination::Refuse;
    }
    match absent {
        None => InventoryDestination::CheckTarget,
        Some(true) => InventoryDestination::Create,
        Some(false) => InventoryDestination::Refuse,
    }
}
