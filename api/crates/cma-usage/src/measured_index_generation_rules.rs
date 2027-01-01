//! Validate generation authority and the fixed set of measured custody roots.

use crate::completeness_contract::digest;
use crate::measured_index_capacity_rules::measured_index_segment_bit;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_generation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedCertificate<'a> {
    pub rows: u64,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedGenerationEvidence<'a> {
    pub generation: u64,
    pub revision: u64,
    pub writer_floor: &'a str,
    pub predecessor: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub backfilled: u64,
    pub ready: bool,
    pub certification: Option<IndexedCertificate<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_generation_rule(evidence, valid)
))]
pub fn measured_index_generation(evidence: IndexedGenerationEvidence<'_>) -> bool {
    if evidence.generation == 0 || evidence.revision == 0 || !digest(evidence.writer_floor) {
        return false;
    }
    if let Some(predecessor) = evidence.predecessor {
        if !digest(predecessor) {
            return false;
        }
    }
    if (evidence.generation == 1) != evidence.predecessor.is_none()
        || evidence.cursor.is_none() != (evidence.backfilled == 0)
        || evidence.ready != evidence.certification.is_some()
    {
        return false;
    }
    match evidence.certification {
        Some(certificate) => {
            certificate.rows == evidence.backfilled && digest(certificate.digest)
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_shard_header_rule(expected_generation, generation, shard, revision, valid)
))]
pub fn measured_index_shard_header(
    expected_generation: u64,
    generation: u64,
    shard: u8,
    revision: u64,
) -> bool {
    expected_generation != 0 && generation == expected_generation && shard < 64 && revision != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedShardTotals {
    pub members: u64,
    pub rows: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    measured_index_add_shard_rule(current, shard, sealed, expected_sealed, rows, next)
))]
pub fn measured_index_add_shard(
    current: &IndexedShardTotals,
    shard: u8,
    sealed: bool,
    expected_sealed: bool,
    rows: u64,
) -> Option<IndexedShardTotals> {
    if sealed != expected_sealed {
        return None;
    }
    let Some(bit) = measured_index_segment_bit(shard) else {
        return None;
    };
    if current.members & bit != 0 {
        return None;
    }
    let total = current.rows as u128 + rows as u128;
    if total > u64::MAX as u128 {
        return None;
    }
    Some(IndexedShardTotals { members: current.members | bit, rows: total as u64 })
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
    measured_index_shards_complete_rule(totals, retained, certified_rows, complete)
))]
pub fn measured_index_shards_complete(
    totals: &IndexedShardTotals,
    retained: usize,
    certified_rows: Option<u64>,
) -> bool {
    if totals.members != u64::MAX || retained != 64 {
        return false;
    }
    match certified_rows {
        Some(floor) => floor <= totals.rows,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(number => ensures
    measured_index_decimal_round_trip_rule(source, rendered, number)
))]
pub fn measured_index_decimal_round_trip(
    source: &str,
    rendered: &Option<(u64, String)>,
) -> Option<u64> {
    match rendered {
        Some((number, canonical)) if canonical.as_str() == source => Some(*number),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedDayEvidence<'a> {
    pub key: &'a str,
    pub rendered: Option<(u64, String)>,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_root_days_rule(days, limit, valid)
))]
pub fn measured_index_root_days(days: &[IndexedDayEvidence<'_>], limit: usize) -> bool {
    if days.len() > limit {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= days.len(), days.len() <= limit,
            forall |i: int| 0 <= i < index ==> measured_index_root_day_valid(&(#[trigger] days@[i])),
        decreases days.len() - index,
    ))]
    while index < days.len() {
        let day = &days[index];
        if !digest(day.digest) || measured_index_decimal_round_trip(day.key, &day.rendered).is_none() {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedShardKey {
    Root,
    Day,
    Hour,
    Series,
    Calendar,
    Predecessor,
    Permits,
    Segment,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
    measured_index_shard_key_rule(kind, fields, key@)
))]
pub fn measured_index_shard_key(kind: IndexedShardKey, fields: &[&str]) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("shard");
        reveal_strlit("shard-day");
        reveal_strlit("shard-hour");
        reveal_strlit("shard-series");
        reveal_strlit("shard-calendar");
        reveal_strlit("shard-predecessor");
        reveal_strlit("permits");
        reveal_strlit("permit-segment");
    }
    let prefix = match kind {
        IndexedShardKey::Root => "shard",
        IndexedShardKey::Day => "shard-day",
        IndexedShardKey::Hour => "shard-hour",
        IndexedShardKey::Series => "shard-series",
        IndexedShardKey::Calendar => "shard-calendar",
        IndexedShardKey::Predecessor => "shard-predecessor",
        IndexedShardKey::Permits => "permits",
        IndexedShardKey::Segment => "permit-segment",
    };
    measured_index_key(prefix, fields)
}

#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures
    measured_index_key_rule(prefix, fields, key@)
))]
pub fn measured_index_key(prefix: &str, fields: &[&str]) -> String {
    let mut key = prefix.to_owned();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            key@ =~= prefix@ + measured_index_key_fields(fields@.take(index as int)),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        key.push(':');
        key.push_str(fields[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let before = fields@.take(index as int);
            let after = fields@.take(index as int + 1);
            assert(after.drop_last() =~= before);
            assert(after.last() == fields@[index as int]);
            reveal_with_fuel(measured_index_key_fields, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(fields@.take(index as int) =~= fields@);
    }
    key
}
