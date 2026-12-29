pub use marker_version::{check_marker_version, MarkerObservation};

verus! {

pub open spec fn marker_version_rule(
    observation: MarkerObservation,
    strict_int32: bool,
    versions: Seq<i32>,
    current: i32,
    result: crate::Result<bool>,
) -> bool {
    if observation.is_none() {
        result == Ok(false)
    } else {
        let (fields_match, short, long) = observation->Some_0;
        let decoded = short.is_some()
            || (!strict_int32 && long.is_some() && i32::MIN <= long->Some_0 <= i32::MAX);
        let version = if short.is_some() { short->Some_0 as int } else { long->Some_0 as int };
        if !fields_match {
            result == Err("migration marker fields malformed")
        } else if !decoded {
            result == Err("migration marker malformed")
        } else if versions.contains(version as i32) {
            result == Ok(version == current as int)
        } else {
            result == Err("unsupported prior schema version")
        }
    }
}

}
