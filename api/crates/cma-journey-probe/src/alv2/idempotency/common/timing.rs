//! Recorded measurements recomputed from their own witnessed stamps.
use super::*;

pub(super) fn timing(
    sample: &Sample,
    clocks: &[Clock],
    key: &str,
    limit: Option<i128>,
    source: Source,
) -> Verdict<()> {
    let elapsed = timing_value(sample, clocks, key, source)?;
    require(
        limit.is_none_or(|limit| elapsed.upper_ns <= limit),
        "timing_limit",
    )
}

pub(super) fn timing_value(
    sample: &Sample,
    clocks: &[Clock],
    key: &str,
    source: Source,
) -> Verdict<crate::alv2::evidence::Elapsed> {
    let measure = sample
        .measurements
        .get(key)
        .ok_or(Issue::Missing("measurement"))?;
    require(
        measure.witness.source == source
            && measure.start.witness.source == source
            && measure.end.witness.source == source,
        "measurement_source",
    )?;
    if source == Source::Runtime {
        require(
            measure.start.at.clock_id == measure.end.at.clock_id
                && measure.start.at.mono_ns.is_some()
                && measure.end.at.mono_ns.is_some(),
            "runtime_checkpoint_clock",
        )?;
    }
    let elapsed = sample_latency(&measure.start.at, &measure.end.at, clocks)
        .map_err(|_| Issue::Contradiction("measurement_clock"))?;
    if elapsed.lower_ns < 0 {
        return Err(Issue::Missing("measurement_order"));
    }
    require(
        u128::try_from(elapsed.upper_ns).ok() == Some(measure.value.get()),
        "measurement_value",
    )?;
    Ok(elapsed)
}
