use crate::completeness_contract::digest_valid;

verus! {
pub open spec fn measured_index_generation_rule(
    evidence: IndexedGenerationEvidence<'_>, valid: bool,
) -> bool {
    let predecessor = match evidence.predecessor {
        Some(value) => evidence.generation > 1 && digest_valid(value@),
        None => evidence.generation == 1,
    };
    let certification = match evidence.certification {
        Some(value) => evidence.ready && value.rows == evidence.backfilled && digest_valid(value.digest@),
        None => !evidence.ready,
    };
    valid == (evidence.revision != 0 && digest_valid(evidence.writer_floor@)
        && predecessor && certification && (evidence.cursor.is_some() == (evidence.backfilled > 0)))
}

pub open spec fn measured_index_shard_header_rule(
    expected_generation: u64, generation: u64, shard: u8, revision: u64, valid: bool,
) -> bool {
    valid == (generation != 0 && generation == expected_generation && shard < 64 && revision != 0)
}

pub open spec fn measured_index_add_shard_rule(
    current: &IndexedShardTotals, shard: u8, sealed: bool, expected_sealed: bool,
    rows: u64, next: Option<IndexedShardTotals>,
) -> bool {
    let bit = 1u64 << shard;
    let surviving = sealed == expected_sealed && shard < 64 && current.members & bit == 0;
    let total = current.rows as int + rows as int;
    &&& (next.is_some() == (surviving && total <= u64::MAX))
    &&& match next {
        Some(after) => after.members == current.members | bit && after.rows as int == total,
        None => true,
    }
}

pub open spec fn measured_index_shards_complete_rule(
    totals: &IndexedShardTotals, retained: usize, certified_rows: Option<u64>, complete: bool,
) -> bool {
    let covered = match certified_rows {
        Some(floor) => floor <= totals.rows,
        None => true,
    };
    complete == (totals.members == u64::MAX && retained == 64 && covered)
}

pub open spec fn measured_index_decimal_round_trip_rule(
    source: &str, rendered: &Option<(u64, String)>, number: Option<u64>,
) -> bool {
    match *rendered {
        Some((parsed, canonical)) if canonical@ == source@ => number == Some(parsed),
        _ => number.is_none(),
    }
}

pub open spec fn measured_index_root_day_valid(day: &IndexedDayEvidence<'_>) -> bool {
    let canonical = match day.rendered {
        Some((_, value)) => value@ == day.key@,
        None => false,
    };
    digest_valid(day.digest@) && canonical
}

pub open spec fn measured_index_root_days_rule(
    days: &[IndexedDayEvidence<'_>], limit: usize, valid: bool,
) -> bool {
    valid == (days@.len() <= limit && (forall |i: int| 0 <= i < days@.len()
        ==> measured_index_root_day_valid(&(#[trigger] days@[i]))))
}

pub open spec fn measured_index_key_prefix(kind: IndexedShardKey) -> Seq<char> {
    match kind {
        IndexedShardKey::Root => "shard"@,
        IndexedShardKey::Day => "shard-day"@,
        IndexedShardKey::Hour => "shard-hour"@,
        IndexedShardKey::Series => "shard-series"@,
        IndexedShardKey::Calendar => "shard-calendar"@,
        IndexedShardKey::Predecessor => "shard-predecessor"@,
        IndexedShardKey::Permits => "permits"@,
        IndexedShardKey::Segment => "permit-segment"@,
    }
}

pub open spec fn measured_index_key_fields(fields: Seq<&str>) -> Seq<char>
    decreases fields.len(),
{
    if fields.len() == 0 {
        Seq::empty()
    } else {
        measured_index_key_fields(fields.drop_last()) + seq![':'] + fields.last()@
    }
}

pub open spec fn measured_index_shard_key_rule(kind: IndexedShardKey, fields: &[&str], key: Seq<char>) -> bool {
    key =~= measured_index_key_prefix(kind) + measured_index_key_fields(fields@)
}

pub open spec fn measured_index_key_rule(prefix: &str, fields: &[&str], key: Seq<char>) -> bool {
    key =~= prefix@ + measured_index_key_fields(fields@)
}
}
