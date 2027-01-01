verus! {

pub open spec fn environment_home_rule(
    view_files: bool, active: bool, mounted: Option<MountedHome>, result: EnvironmentHome,
) -> bool {
    match result {
        EnvironmentHome::Forbidden => !view_files,
        EnvironmentHome::Inactive => view_files && !active,
        EnvironmentHome::CheckMount => view_files && active && mounted is None,
        EnvironmentHome::Record(state) => view_files && active && mounted == Some(state),
    }
}

pub open spec fn environment_background_rule(adapter: bool, history: bool, active: bool, result: bool) -> bool {
    result <==> adapter && history && active
}

pub open spec fn environment_observation_rule(
    observed: bool, claimed: Option<bool>, capacity: Option<bool>, result: CacheObservation,
) -> bool {
    let holds_claim = !observed && claimed == Some(true);
    match result {
        CacheObservation::Retain => observed || claimed == Some(false),
        CacheObservation::Claim => !observed && claimed is None,
        CacheObservation::ReadCapacity => holds_claim && capacity is None,
        CacheObservation::Release => holds_claim && capacity == Some(false),
        CacheObservation::Start => holds_claim && capacity == Some(true),
    }
}

pub open spec fn environment_retry_rule(browser: bool, control: bool, result: bool) -> bool {
    result <==> !(!browser && !control)
}

pub open spec fn environment_retry_delay_rule(digest_byte: u8, seconds: u64) -> bool {
    2 <= seconds <= 4 && seconds as int - 2 == (digest_byte as int) % 3
}

pub open spec fn environment_writable_rule(
    home: EnvironmentHome, mutation: Option<bool>, result: Option<bool>,
) -> bool {
    result == if home == EnvironmentHome::Record(MountedHome::Available) {
        mutation
    } else {
        Some(false)
    }
}

}
