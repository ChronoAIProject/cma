//! Capacity gates used by an individual measured custody manifest.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_capacity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedPermit {
    Register(u8),
    Spend { segment: u8, used: usize },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedDayAdmission {
    Invalid,
    Retained,
    Full,
    Register,
}

#[cfg_attr(verus_keep_ghost, verus_spec(partition => ensures
    measured_index_partition_rule(first, second, partition)
))]
pub fn measured_index_partition(first: u8, second: u8) -> (u8, u8) {
    (first % 64, second % 64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(bit => ensures measured_index_segment_bit_rule(segment, bit)))]
pub fn measured_index_segment_bit(segment: u8) -> Option<u64> {
    if segment < 64 {
        Some(1u64 << segment)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures measured_index_register_permit_rule(registered, segment, next)
))]
pub fn measured_index_register_permit(registered: u64, segment: u8) -> Option<u64> {
    let Some(bit) = measured_index_segment_bit(segment) else {
        return None;
    };
    if registered & bit != 0 {
        None
    } else {
        Some(registered | bit)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(choice =>
    ensures measured_index_select_permit_rule(registered, segment, used, capacity, choice)
))]
pub fn measured_index_select_permit(
    registered: u64,
    segment: u8,
    used: Option<usize>,
    capacity: usize,
) -> Result<Option<IndexedPermit>, ()> {
    let Some(bit) = measured_index_segment_bit(segment) else {
        return Err(());
    };
    match (registered & bit != 0, used) {
        (false, None) => Ok(Some(IndexedPermit::Register(segment))),
        (true, Some(used)) if 1 <= used && used < capacity => {
            Ok(Some(IndexedPermit::Spend { segment, used }))
        }
        (true, Some(used)) if used == capacity => Ok(None),
        _ => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures measured_index_usage_row_rule(registered, segment, used, capacity, valid)
))]
pub fn measured_index_usage_row(
    registered: u64,
    segment: u8,
    used: usize,
    capacity: usize,
) -> bool {
    let Some(bit) = measured_index_segment_bit(segment) else {
        return false;
    };
    registered & bit != 0 && 1 <= used && used <= capacity
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_usage_matches_rule(registered, usage, capacity, valid)
))]
pub fn measured_index_usage_matches(
    registered: u64,
    usage: &[(u8, usize)],
    capacity: usize,
) -> bool {
    let mut remaining = registered;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= usage.len(),
            remaining == measured_index_remaining(registered, usage@.take(index as int)),
            forall |i: int| 0 <= i < index ==> measured_index_usage_row_rule(
                measured_index_remaining(registered, usage@.take(i)),
                (#[trigger] usage@[i]).0, usage@[i].1, capacity, true),
        decreases usage.len() - index,
    ))]
    while index < usage.len() {
        let (segment, used) = usage[index];
        if !measured_index_usage_row(remaining, segment, used, capacity) {
            return false;
        }
        remaining &= !(1u64 << segment);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(usage@.take(index as int + 1).drop_last() =~= usage@.take(index as int));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(usage@.take(index as int) =~= usage@);
    }
    remaining == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures
    measured_index_first_permit_rule(registered, offset, usage, capacity, choice)
))]
pub fn measured_index_first_permit(
    registered: u64,
    offset: u8,
    usage: &[Option<usize>],
    capacity: usize,
) -> Result<Option<IndexedPermit>, ()> {
    if offset >= 64 || usage.len() != 64 {
        return Err(());
    }
    let mut distance = 0u16;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant distance <= 64, offset < 64, usage.len() == 64,
            measured_index_full_permit_prefix(registered, offset, usage, capacity, distance as int),
        decreases 64 - distance,
    ))]
    while distance < 64 {
        let segment = ((offset as u16 + distance) % 64) as u8;
        match measured_index_select_permit(registered, segment, usage[segment as usize], capacity) {
            Ok(None) => distance += 1,
            choice => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let candidate = distance as int;
                    assert(measured_index_slot(offset, candidate) == segment as int);
                    assert(exists |position: int| 0 <= position < 64
                        && measured_index_full_permit_prefix(registered, offset, usage, capacity, position)
                        && measured_index_select_permit_rule(
                            registered, measured_index_slot(offset, position) as u8,
                            usage@[measured_index_slot(offset, position)], capacity, choice));
                }
                return choice;
            }
        }
    }
    Ok(None)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_day_count_rule(days, capacity, valid)
))]
pub fn measured_index_day_count(days: usize, capacity: usize) -> bool {
    days <= capacity
}

#[cfg_attr(verus_keep_ghost, verus_spec(admission => ensures
    measured_index_day_admission_rule(days, capacity, present, admission)
))]
pub fn measured_index_day_admission(
    days: usize,
    capacity: usize,
    present: bool,
) -> IndexedDayAdmission {
    if !measured_index_day_count(days, capacity) {
        IndexedDayAdmission::Invalid
    } else if present {
        IndexedDayAdmission::Retained
    } else if days == capacity {
        IndexedDayAdmission::Full
    } else {
        IndexedDayAdmission::Register
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_days_match_rule(expected, observed, limit, same)
))]
pub fn measured_index_days_match(expected: &[u64], observed: &[u64], limit: usize) -> bool {
    if expected.len() > limit || expected.len() != observed.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(), expected.len() <= limit, expected.len() == observed.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] expected@[i]) == observed@[i],
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index] != observed[index] {
            return false;
        }
        index += 1;
    }
    true
}
