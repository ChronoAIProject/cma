verus! {

pub open spec fn payload_millis_rule(seconds: u64, result: Option<u64>) -> bool {
    match result {
        Some(value) => value as int == seconds * 1000 && value as int <= i64::MAX,
        None => seconds as int * 1000 > i64::MAX,
    }
}

pub open spec fn payload_sequence_rule(previous: u64, cutoff: u64, now: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => now >= cutoff && next as int == previous + 1 && next as int <= i64::MAX,
        None => now < cutoff || previous as int + 1 > i64::MAX,
    }
}

pub open spec fn payload_missing_range_rule(tracking_start: u64, capture_start: u64, result: Option<(u64, u64)>) -> bool {
    result.is_some() == (tracking_start < capture_start)
        && (result matches Some(range) ==> range == (tracking_start, capture_start))
}

pub open spec fn payload_fact_count_rule(facts: usize, ids: usize, result: usize) -> bool {
    result <= facts && result <= ids && (result == facts || result == ids)
}

pub open spec fn payload_id_inputs_rule(
    stream: &str, epoch: &str, first_revision: u64, transaction: &str, revision: u64,
    result: PayloadIdInputs<'_>,
) -> bool {
    result.opening == (stream, epoch, first_revision) && result.usage == (stream, transaction, revision)
}

pub open spec fn payload_before_at(left: Seq<u8>, right: Seq<u8>, index: int) -> bool {
    0 <= index <= left.len() && index < right.len()
        && left.take(index) == right.take(index)
        && (index == left.len() || left[index] < right[index])
}

pub open spec fn payload_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    exists |index: int| #[trigger] payload_before_at(left, right, index)
}

pub open spec fn payload_fact_order_rule(left: Seq<u8>, right: Seq<u8>, result: Ordering) -> bool {
    match result {
        Ordering::Less => payload_before(left, right),
        Ordering::Equal => left == right,
        Ordering::Greater => payload_before(right, left),
    }
}

pub open spec fn payload_bindings_rule(
    running: bool, disk_gib: u32, fields: &PayloadResourceFields<'_>, result: Option<PayloadBindings<'_>>,
) -> bool {
    let runtime_ready = fields.runtime_id.is_some() && fields.runtime_generation.is_some();
    let home_ready = fields.home_id.is_some() && fields.home_generation.is_some();
    &&& result.is_some() == ((!running || runtime_ready) && (disk_gib == 0 || home_ready))
    &&& (result matches Some(bindings) ==> {
        &&& bindings.runtime.is_some() == runtime_ready
        &&& bindings.home.is_some() == home_ready
        &&& (bindings.runtime matches Some((id, generation)) ==>
            fields.runtime_id == Some(id) && fields.runtime_generation == Some(generation))
        &&& (bindings.home matches Some((id, generation)) ==>
            fields.home_id == Some(id) && fields.home_generation == Some(generation))
    })
}

pub open spec fn billing_uuid_value_rule(key_prefix: u128, result: u128) -> bool {
    &&& (result >> 76) & 15u128 == 4u128
    &&& (result >> 62) & 3u128 == 2u128
    &&& (result ^ key_prefix) & !((15u128 << 76) | (3u128 << 62)) == 0
}

}
