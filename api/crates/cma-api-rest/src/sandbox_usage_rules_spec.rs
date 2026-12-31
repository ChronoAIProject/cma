verus! {

pub open spec fn sandbox_usage_observation_rule(requested: u64, observed: u64, result: u64) -> bool {
    &&& requested <= result
    &&& observed <= result
    &&& (result == requested || result == observed)
}

pub open spec fn sandbox_usage_page_rule<T>(
    limit: Option<u16>, cursor: &Option<T>, result: (u16, &Option<T>),
) -> bool {
    &&& result.1 == cursor
    &&& (limit.is_none() ==> result.0 == 50)
    &&& (limit.is_some() ==> result.0 == limit.unwrap())
}

pub open spec fn sandbox_usage_display_rule(
    uptime: u64, cpu: u64, memory: u64, disk: u64, result: SandboxUsageDisplay,
) -> bool {
    &&& result.uptime_seconds == uptime
    &&& result.cpu.count == cpu
    &&& result.memory.count == memory
    &&& result.disk.count == disk
    &&& result.cpu.units_per_hour == 1_000 * 60 * 60
    &&& result.memory.units_per_hour == 1_024 * 60 * 60
    &&& result.disk.units_per_hour == 60 * 60
}

pub open spec fn sandbox_usage_clock_rule<E>(observed: Result<u64, E>, result: u64) -> bool {
    &&& (observed is Ok ==> result == observed->Ok_0)
    &&& (observed is Err ==> result == 0)
}

pub open spec fn usage_snapshot_time_rule(retained: Option<u64>, result: UsageSnapshotTime) -> bool {
    &&& (retained.is_none() ==> result is ReadClock)
    &&& (retained.is_some() ==> result == UsageSnapshotTime::Retained(retained.unwrap()))
}

pub open spec fn usage_query_rule<Q, E, F>(
    decoded: Result<Q, E>, invalid: F, result: Result<Q, F>,
) -> bool {
    &&& (decoded is Ok ==> result == Ok(decoded->Ok_0))
    &&& (decoded is Err ==> result == Err(invalid))
}

}
