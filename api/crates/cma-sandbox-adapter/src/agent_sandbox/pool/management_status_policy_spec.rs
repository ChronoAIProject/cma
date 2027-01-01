verus! {

pub open spec fn native_pool_target_rule(value: Option<u64>, result: Option<u32>) -> bool {
    match value {
        Some(value) if value <= 1_000 => result is Some && result.unwrap() as int == value as int,
        _ => result is None,
    }
}

pub open spec fn native_pool_ready_rule(
    generation: Option<i64>,
    observed_generation: Option<i64>,
    value: Option<Option<u64>>,
    result: (bool, Option<u32>),
) -> bool {
    let observed = generation is Some
        && generation.unwrap() > 0
        && observed_generation == generation;
    result.0 == observed
        && if !observed || value is None {
            result.1 == Some(0)
        } else {
            match value.unwrap() {
                Some(count) if count <= 10_000 =>
                    result.1 is Some && result.1.unwrap() as int == count as int,
                _ => result.1 is None,
            }
        }
}

pub open spec fn native_pool_canary_target_rule(cold_canary: bool, replicas: u32, result: bool) -> bool {
    !result <==> cold_canary && replicas != 0
}

}
