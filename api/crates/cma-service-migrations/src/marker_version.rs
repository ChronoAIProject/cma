#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub type MarkerObservation = Option<(bool, Option<i32>, Option<i64>)>;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::marker_version_rule(observation, strict_int32, versions@, current, result)))]
pub fn check_marker_version(
    observation: MarkerObservation,
    strict_int32: bool,
    versions: &[i32],
    current: i32,
) -> crate::Result<bool> {
    let Some((fields_match, short, long)) = observation else {
        return Ok(false);
    };
    if !fields_match {
        return Err("migration marker fields malformed");
    }
    let version = match (short, long) {
        (Some(value), _) => value,
        (None, Some(value))
            if !strict_int32 && i64::from(i32::MIN) <= value && value <= i64::from(i32::MAX) =>
        {
            value as i32
        }
        _ => return Err("migration marker malformed"),
    };
    if versions.contains(&version) {
        Ok(version == current)
    } else {
        Err("unsupported prior schema version")
    }
}
