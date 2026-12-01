use super::{coverage, timing};
use crate::alv2::{
    evidence::{self, tests as fixture},
    types::{
        CaseClass, Event, Execution, Measure, MeasureUnit, PlanCase, Row, Source, Stats, Verdict,
    },
};

fn assess(row: Row, variant: &str, class: CaseClass, values: &[(&str, &[u128])]) -> Vec<Stats> {
    let manifest = fixture::manifest();
    let now = fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1);
    let witness = fixture::witness("runner", Source::Runner);
    let population = fixture::id(variant);
    let manifest_sha = evidence::digest(b"fixture");
    let count = values.first().unwrap().1.len();
    assert!(values.iter().all(|(_, values)| values.len() == count));
    let cases: Vec<_> = (0..count)
        .map(|index| {
            let ordinal = index + 1;
            let case = PlanCase {
                case_id: timing::id(format!("case-{ordinal}")),
                row_id: row,
                variant: population.clone(),
                population: population.clone(),
                class,
                fixture_id: fixture::id("fixture"),
                ordinal: fixture::uint(ordinal as u64),
                max_observation_ns: fixture::ns(400_000_000_000),
                expected_fault_kinds: vec![],
                scenario_offset_tolerance_ns: fixture::ns(0),
                max_observation_gap_ns: fixture::ns(0),
            };
            let mut sample = evidence::sample_for_case(
                &manifest,
                &manifest_sha,
                &case,
                timing::id(format!("sample-{ordinal}")),
                &now,
                Execution::Completed,
                fixture::id("observed"),
            )
            .unwrap();
            for &(key, values) in values {
                let mut later = now.clone();
                later.mono_ns = Some(fixture::ns(100 + values[index]));
                let mut end_witness = witness.clone();
                end_witness.at = later.clone();
                sample.measurements.insert(
                    key.into(),
                    Measure {
                        value: fixture::ns(20_000_000),
                        unit: MeasureUnit::Ns,
                        start: Event {
                            at: now.clone(),
                            witness: witness.clone(),
                        },
                        end: Event {
                            at: later,
                            witness: end_witness,
                        },
                        witness: witness.clone(),
                    },
                );
            }
            (case, sample)
        })
        .collect();
    let required = coverage::requirement(row)
        .variants
        .iter()
        .find(|required| required.name == variant)
        .unwrap();
    let plans = cases
        .iter()
        .map(|(case, sample)| (case, Some(sample)))
        .collect::<Vec<_>>();
    required
        .measurements
        .iter()
        .map(|measure| {
            timing::assess(
                &population,
                measure,
                &plans,
                &manifest.clocks,
                required.minimum_cases,
                0,
            )
        })
        .collect()
}

fn p95_vector(lower: u128, boundary: u128, upper: u128) -> [u128; 100] {
    let mut values = [lower; 100];
    values[94] = boundary;
    values[95..].fill(upper);
    values
}

fn single_sla(row: Row, variant: &str, values: &[u128]) -> Stats {
    assess(row, variant, CaseClass::Sla, &[("e2e", values)])
        .pop()
        .unwrap()
}

fn verdict(stats: &Stats, id: &str) -> Verdict {
    stats
        .checks
        .iter()
        .find(|check| check.check_id.as_str() == id)
        .unwrap()
        .verdict
}

#[test]
fn report_recomputes_thresholds_and_provenance() {
    let measured = single_sla(
        Row::Row814,
        "turn_admit",
        &p95_vector(20_000_000, 40_000_001, 41_000_000),
    );
    assert_eq!(measured.n.get(), 100);
    assert_eq!(measured.p95_ns.unwrap().get(), 40_000_001);
    assert_eq!(measured.p95_ms, Some(40.0));
    assert_eq!(verdict(&measured, "p95"), Verdict::Fail);
}

#[test]
fn f02_turn_admit_at_p95_bound() {
    let stats = single_sla(
        Row::Row814,
        "turn_admit",
        &p95_vector(20_000_000, 40_000_000, 41_000_000),
    );
    assert_eq!(stats.n.get(), 100);
    assert_eq!(stats.p50_ns.unwrap().get(), 20_000_000);
    assert_eq!(stats.p95_ns.unwrap().get(), 40_000_000);
    assert_eq!(stats.max_ns.unwrap().get(), 41_000_000);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
}

#[test]
fn f03_turn_admit_one_nanosecond_over_p95() {
    let stats = single_sla(
        Row::Row814,
        "turn_admit",
        &p95_vector(20_000_000, 40_000_001, 41_000_000),
    );
    assert_eq!(stats.p95_ms, Some(40.0));
    assert_eq!(verdict(&stats, "p95"), Verdict::Fail);
}

#[test]
fn f04_paused_workspace_delete_has_no_individual_p95_cap() {
    let stats = single_sla(
        Row::Row812,
        "workspace_delete_paused",
        &p95_vector(50_000_000, 80_000_000, 90_000_000),
    );
    assert_eq!(stats.max_ns.unwrap().get(), 90_000_000);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
    assert_eq!(stats.n_failed.get(), 0);
}

#[test]
fn f05_paused_workspace_delete_p95_fails_at_one_nanosecond_over() {
    let stats = single_sla(
        Row::Row812,
        "workspace_delete_paused",
        &p95_vector(50_000_000, 80_000_001, 90_000_000),
    );
    assert_eq!(stats.p95_ms, Some(80.0));
    assert_eq!(verdict(&stats, "p95"), Verdict::Fail);
}

fn warm(p50: u128) -> Stats {
    let mut values = p95_vector(1_000_000_000, 4_000_000_000, 4_100_000_000);
    values[49] = p50;
    values[50..94].fill(2_000_000_000);
    single_sla(Row::Row811A, "warm_standard", &values)
}

#[test]
fn f06_warm_create_exact_p50_and_p95() {
    let stats = warm(1_800_000_000);
    assert_eq!(stats.p50_ns.unwrap().get(), 1_800_000_000);
    assert_eq!(stats.p95_ns.unwrap().get(), 4_000_000_000);
    assert_eq!(verdict(&stats, "p50"), Verdict::Pass);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
}

#[test]
fn f07_warm_create_p50_fails_independently() {
    let stats = warm(1_800_000_001);
    assert_eq!(verdict(&stats, "p50"), Verdict::Fail);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
}

fn cold(max: u128) -> Stats {
    let mut values = p95_vector(10_000_000_000, 35_000_000_000, 36_000_000_000);
    values[99] = max;
    single_sla(Row::Row811B, "cold_standard", &values)
}

#[test]
fn f08_cold_create_exact_individual_cap() {
    let stats = cold(120_000_000_000);
    assert_eq!(stats.p95_ns.unwrap().get(), 35_000_000_000);
    assert_eq!(stats.max_ns.unwrap().get(), 120_000_000_000);
    assert_eq!(verdict(&stats, "max.case-100"), Verdict::Pass);
}

#[test]
fn f09_cold_create_individual_cap_fails_despite_passing_quantiles() {
    let stats = cold(120_000_000_001);
    assert_eq!(verdict(&stats, "max.case-100"), Verdict::Fail);
    assert_eq!(verdict(&stats, "p50"), Verdict::Pass);
    assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
}

#[test]
fn f10_turn_interrupt_cap_is_inclusive() {
    for (value, expected) in [
        (5_000_000_000, Verdict::Pass),
        (5_000_000_001, Verdict::Fail),
    ] {
        let mut durations = p95_vector(1_000_000_000, 1_500_000_000, 1_600_000_000);
        durations[99] = value;
        let stats = single_sla(Row::Row814, "turn_interrupt", &durations);
        assert_eq!(stats.max_ns.unwrap().get(), value);
        assert_eq!(verdict(&stats, "max.case-100"), expected);
        assert_eq!(verdict(&stats, "p95"), Verdict::Pass);
    }
}

#[test]
fn f11_retirement_api_and_full_have_separate_quantiles() {
    let api = p95_vector(25_000_000, 50_000_000, 55_000_000);
    let full = p95_vector(15_000_000_000, 25_000_000_000, 26_000_000_000);
    let values = assess(
        Row::Row819,
        "retire_active",
        CaseClass::Sla,
        &[("api", &api), ("full", &full)],
    );
    assert_eq!(values[0].p95_ns.unwrap().get(), 50_000_000);
    assert_eq!(values[1].p95_ns.unwrap().get(), 25_000_000_000);
    assert!(values
        .iter()
        .all(|stats| verdict(stats, "p95") == Verdict::Pass));
}

#[test]
fn f12_retire_fault_api_limit_is_strict() {
    let values = assess(
        Row::Row819,
        "retire_paused",
        CaseClass::Fault,
        &[
            ("api", &[49_000_000, 50_000_000, 49_000_000]),
            ("full", &[25_000_000_000; 3]),
        ],
    );
    assert_eq!(verdict(&values[0], "max.case-2"), Verdict::Fail);
    assert_eq!(verdict(&values[1], "max.case-2"), Verdict::Pass);
}
