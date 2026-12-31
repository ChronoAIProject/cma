verus! {

pub open spec fn exact_duration_parts(nanos: u128, parts: (u64, u32)) -> bool {
    &&& parts.1 < 1_000_000_000
    &&& (parts.0 as int) * 1_000_000_000 + parts.1 as int == nanos as int
}

}
