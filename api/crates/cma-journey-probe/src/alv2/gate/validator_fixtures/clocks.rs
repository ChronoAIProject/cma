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

#[test]
fn f43_absent_clock_blocks_and_conflicting_incarnation_fails() {
    for (conflicting, expected, reason) in [
        (false, Verdict::Blocked, "missing_clock_descriptor.case-1"),
        (true, Verdict::Fail, "conflicting_clock_descriptor.case-1"),
    ] {
        let stats = assess_observation(
            Row::Row821,
            "startup_50k",
            CaseClass::Workload,
            &[("readyz", &[2_000_000_000])],
            |_, sample| {
                if conflicting {
                    let mut official = fixture::clock("runner", Source::Runner);
                    official.incarnation_ref = fixture::id("different-process");
                    sample.observed_clocks.push(official);
                } else {
                    let measure = sample.measurements.get_mut("readyz").unwrap();
                    let at = fixture::stamp("new-process", "2026-01-01T00:00:02Z", None, 1);
                    measure.end.at = at.clone();
                    measure.end.witness.at = at;
                }
                true
            },
        )
        .pop()
        .unwrap();
        assert_eq!(verdict(&stats, reason), expected);
        assert_eq!(stats.n.get(), 0);
    }
}

#[test]
fn f44_gaps_and_counter_resets_block_the_actual_process_series() {
    use crate::alv2::multireplica::{
        metrics::{Point, Series},
        CheckError, Process,
    };
    let process = Process {
        replica: "fixture-am",
        incarnation: "fixture-am-process",
    };
    let gap = [
        Point {
            time_ns: 0,
            value: 100,
        },
        Point {
            time_ns: 9,
            value: 110,
        },
        Point {
            time_ns: 15,
            value: 111,
        },
    ];
    let reset = [
        Point {
            time_ns: 0,
            value: 100,
        },
        Point {
            time_ns: 7,
            value: 10,
        },
        Point {
            time_ns: 15,
            value: 111,
        },
    ];
    for (points, reason) in [
        (&gap[..], "metric_observation_gap"),
        (&reset[..], "counter_reset_or_inconsistent_incarnation"),
    ] {
        let series = Series { process, points };
        assert_eq!(series.process.incarnation, "fixture-am-process");
        assert_eq!(
            series.counter_delta(15, 8),
            Err(CheckError::Blocked(reason))
        );
    }
}
