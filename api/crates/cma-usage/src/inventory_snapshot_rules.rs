//! Selection of retained turn keys in the inventory's simple-collation scan.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_snapshot_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(precedes => ensures
    inventory_key_order_rule(left@, right@, precedes)
))]
pub fn inventory_key_precedes(left: &[u8], right: &[u8]) -> bool {
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            position <= left.len() && position <= right.len(),
            inventory_equal_prefix(left@, right@, position as int),
        decreases left.len() - position
    ))]
    while position < left.len() && position < right.len() {
        if left[position] != right[position] {
            #[cfg(verus_keep_ghost)]
            vstd::prelude::proof! {
                let first = position as int;
                assert(inventory_first_difference(left@, right@, first));
                if left@[first] > right@[first] {
                    assert(!inventory_equal_prefix(left@, right@, left@.len() as int));
                    assert forall |other: int| #[trigger] inventory_first_difference(left@, right@, other)
                        implies left@[other] > right@[other] by {
                        if other < first {
                            assert(left@[other] == right@[other]);
                        } else if first < other {
                            assert(left@[first] == right@[first]);
                        }
                    }
                }
            }
            return left[position] < right[position];
        }
        position += 1;
    }
    left.len() < right.len()
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    inventory_turn_key_rule(key@, prior, allowed)
))]
pub fn inventory_turn_key_allowed(key: &[u8], prior: Option<&[u8]>) -> bool {
    if key.len() < 5
        || key[0] != b't'
        || key[1] != b'u'
        || key[2] != b'r'
        || key[3] != b'n'
        || key[4] != b':'
    {
        return false;
    }
    match prior {
        Some(previous) => inventory_key_precedes(previous, key),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryAgentSource {
    Missing,
    Quarantined,
    Decode,
}

#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures
    inventory_agent_source_rule(present, quarantined, source)
))]
pub fn inventory_agent_source(present: bool, quarantined: bool) -> InventoryAgentSource {
    if !present {
        InventoryAgentSource::Missing
    } else if quarantined {
        InventoryAgentSource::Quarantined
    } else {
        InventoryAgentSource::Decode
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryScanRow {
    ReadAgent,
    Settled(usize),
    Limit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    inventory_scan_row_rule(settled, previous, next)
))]
pub fn inventory_scan_row(settled: bool, previous: usize) -> InventoryScanRow {
    if !settled {
        return InventoryScanRow::ReadAgent;
    }
    match previous.checked_add(1) {
        Some(count) => InventoryScanRow::Settled(count),
        None => InventoryScanRow::Limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    inventory_decimal_number_rule(unsigned, result)
))]
pub fn inventory_decimal_number(unsigned: Option<u64>) -> Result<u64, ()> {
    match unsigned {
        Some(units) => Ok(units),
        None => Err(()),
    }
}
