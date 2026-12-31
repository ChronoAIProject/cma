verus! {

pub open spec fn lane_version(lane: ReleasedLane, agent: &str, machine: Option<&str>, result: Option<&str>) -> bool {
    let version = if lane is Agent { Some(agent) } else { machine };
    result == if version.is_some() && (version->Some_0)@.len() > 0 { version } else { None }
}

}
