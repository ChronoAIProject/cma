use super::*;

#[test]
fn f35_common_utc_offset_does_not_change_monotonic_elapsed() {
    let stats = assess_observation(
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[40_000_000; 100])],
        |_, sample| {
            let measure = sample.measurements.get_mut("e2e").unwrap();
            measure.start.at =
                fixture::stamp("runner", "2026-01-01T00:00:05Z", Some(1_000_000_000), 1);
            measure.end.at =
                fixture::stamp("runner", "2026-01-01T00:00:05.040Z", Some(1_040_000_000), 1);
            measure.start.witness.at = measure.start.at.clone();
            measure.end.witness.at = measure.end.at.clone();
            true
        },
    )
    .pop()
    .unwrap();
    assert_eq!(stats.p95_ns.unwrap().get(), 40_000_000);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
}

#[test]
fn f36_reverse_monotonic_interval_refuses_positive_producer_duration() {
    let stats = assess_observation(
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[40_000_000; 100])],
        |index, sample| {
            if index == 0 {
                let measure = sample.measurements.get_mut("e2e").unwrap();
                measure.start.at.mono_ns = Some(fixture::ns(1_040_000_000));
                measure.end.at.mono_ns = Some(fixture::ns(1_000_000_000));
                measure.start.witness.at = measure.start.at.clone();
                measure.end.witness.at = measure.end.at.clone();
                measure.value = fixture::ns(40_000_000);
            }
            true
        },
    )
    .pop()
    .unwrap();
    assert_eq!(stats.n_failed.get(), 1);
    assert_eq!(verdict(&stats, "reversed_elapsed.case-1"), Verdict::Fail);
}

fn cross_clock_readiness(uncertainty: u128) -> Stats {
    assess_observation(
        Row::Row821,
        "startup_50k",
        CaseClass::Workload,
        &[("readyz", &[1_998_000_000])],
        |_, sample| {
            sample
                .observed_clocks
                .push(fixture::clock("new-am", Source::ServiceMetrics));
            let measure = sample.measurements.get_mut("readyz").unwrap();
            measure.start.at = fixture::stamp("runner", "2026-01-01T00:00:00Z", None, 1_000_000);
            measure.end.at =
                fixture::stamp("new-am", "2026-01-01T00:00:01.998Z", None, uncertainty);
            measure.start.witness.at = measure.start.at.clone();
            measure.end.witness = fixture::witness("new-am", Source::ServiceMetrics);
            measure.end.witness.at = measure.end.at.clone();
            true
        },
    )
    .pop()
    .unwrap()
}

#[test]
fn f37_readiness_cross_clock_upper_bound_can_equal_cap() {
    let stats = cross_clock_readiness(1_000_000);
    assert_eq!(stats.max_ns.unwrap().get(), 2_000_000_000);
    assert_eq!(verdict(&stats, "max.case-1"), Verdict::Pass);
}

#[test]
fn f38_readiness_cross_clock_one_extra_nanosecond_fails_cap() {
    let stats = cross_clock_readiness(1_000_001);
    assert_eq!(stats.max_ns.unwrap().get(), 2_000_000_001);
    assert_eq!(verdict(&stats, "max.case-1"), Verdict::Fail);
}
