mod agent_authority;
mod clocks;
mod credential_retirement;
mod distributed;
mod inputs;
mod matrix;
mod pause;
mod reconciliation;
mod replica_limits;
mod rollback;

pub(super) use matrix::planned_matrix;

use super::{coverage, timing};
use crate::alv2::{
    evidence::{self, source::ClockCalibration, tests as fixture},
    types::{
        CaseClass, Event, Execution, Manifest, Measure, MeasureUnit, PlanCase, Row, Sample, Sha,
        Source, Stats, Verdict,
    },
};
use std::{fs, path::Path};

fn materialize_clocks(root: &Path, manifest: &mut Manifest, sources: &[(&str, Source)]) {
    fs::create_dir_all(root.join("artifacts")).unwrap();
    for &(name, source) in sources {
        let mut clock = fixture::clock(name, source);
        let locator = clock.calibration_ref.locator.clone().unwrap();
        let calibration = ClockCalibration::for_clock(manifest, &clock, locator);
        let bytes = serde_json::to_vec(&calibration).unwrap();
        fs::write(root.join(&clock.calibration_ref.path), &bytes).unwrap();
        clock.calibration_ref.sha256 = evidence::digest(&bytes);
        manifest.clocks.retain(|existing| existing.source != source);
        manifest.clocks.push(clock);
    }
}

fn assess(row: Row, variant: &str, class: CaseClass, values: &[(&str, &[u128])]) -> Vec<Stats> {
    assess_observation(row, variant, class, values, |_, _| true)
}

fn assess_observation(
    row: Row,
    variant: &str,
    class: CaseClass,
    values: &[(&str, &[u128])],
    retain: impl Fn(usize, &mut Sample) -> bool,
) -> Vec<Stats> {
    let manifest = fixture::manifest();
    let population = fixture::id(variant);
    let cases = observations(
        &manifest,
        &evidence::digest(b"fixture"),
        row,
        variant,
        class,
        values,
    );
    let cases: Vec<_> = cases
        .into_iter()
        .enumerate()
        .map(|(index, (case, mut sample))| {
            let sample = retain(index, &mut sample).then_some(sample);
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
        .map(|(case, sample)| (case, sample.as_ref()))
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

fn observations(
    manifest: &Manifest,
    manifest_sha: &Sha,
    row: Row,
    variant: &str,
    class: CaseClass,
    values: &[(&str, &[u128])],
) -> Vec<(PlanCase, Sample)> {
    let now = fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1);
    let witness = fixture::witness("runner", Source::Runner);
    let population = fixture::id(variant);
    let count = values.first().unwrap().1.len();
    assert!(values.iter().all(|(_, values)| values.len() == count));
    (0..count)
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
                manifest,
                manifest_sha,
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
                        value: fixture::ns(values[index]),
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
        .collect()
}

pub(super) fn p95_vector(lower: u128, boundary: u128, upper: u128) -> [u128; 100] {
    let mut values = [lower; 100];
    values[94] = boundary;
    values[95..].fill(upper);
    values
}

pub(super) fn single_sla(row: Row, variant: &str, values: &[u128]) -> Stats {
    assess(row, variant, CaseClass::Sla, &[("e2e", values)])
        .pop()
        .unwrap()
}

pub(super) fn verdict(stats: &Stats, id: &str) -> Verdict {
    stats
        .checks
        .iter()
        .find(|check| check.check_id.as_str() == id)
        .unwrap()
        .verdict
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

#[test]
fn f21_one_missing_sample_blocks_the_population() {
    let stats = assess_observation(
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[20_000_000; 100])],
        |index, _| index != 99,
    )
    .pop()
    .unwrap();
    assert_eq!(stats.n_planned.get(), 100);
    assert_eq!(stats.n.get(), 99);
    assert_eq!(stats.n_missing.get(), 1);
    assert_eq!(verdict(&stats, "missing_sample.case-100"), Verdict::Blocked);
    assert_eq!(verdict(&stats, "minimum_observations"), Verdict::Blocked);
}

#[test]
fn f22_missing_population_has_null_statistics() {
    let stats = assess_observation(
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[20_000_000; 100])],
        |_, _| false,
    )
    .pop()
    .unwrap();
    assert_eq!(stats.n.get(), 0);
    assert_eq!(stats.n_missing.get(), 100);
    assert_eq!(
        (stats.p50_ns, stats.p95_ns, stats.min_ns, stats.max_ns),
        (None, None, None, None)
    );
    assert_eq!(verdict(&stats, "p95"), Verdict::Blocked);
}

#[test]
fn f23_failed_healthy_attempt_survives_a_successful_retry() {
    use crate::alv2::types::{Attempt, AttemptOutcome};
    let stats = assess_observation(
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[20_000_000; 100])],
        |index, sample| {
            if index == 49 {
                let failed = Attempt {
                    attempt_id: fixture::id("failed"),
                    ordinal: fixture::uint(1),
                    subject_ref: fixture::id("primary"),
                    replica_ref: None,
                    request_sha256: None,
                    logical_key_sha256: None,
                    dispatch: fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1),
                    finished: None,
                    http_status: None,
                    outcome: AttemptOutcome::TransportError,
                    receipt_sha256: None,
                    resource_refs: vec![],
                    witness: fixture::witness("runner", Source::Runner),
                };
                let retry = Attempt {
                    attempt_id: fixture::id("retried"),
                    ordinal: fixture::uint(2),
                    http_status: Some(200),
                    outcome: AttemptOutcome::Response,
                    ..failed.clone()
                };
                sample.attempts = vec![failed, retry];
            }
            true
        },
    )
    .pop()
    .unwrap();
    assert_eq!(stats.n_failed.get(), 1);
    assert_eq!(
        verdict(&stats, "execution_incomplete.case-50"),
        Verdict::Fail
    );
    assert_eq!(verdict(&stats, "minimum_observations"), Verdict::Blocked);
}

#[test]
fn f24_manifest_cannot_declare_an_insufficient_population() {
    let stats = single_sla(Row::Row814, "turn_admit", &[20_000_000; 99]);
    assert_eq!(stats.n_planned.get(), 99);
    assert_eq!(stats.n.get(), 99);
    assert_eq!(stats.n_missing.get(), 0);
    assert_eq!(verdict(&stats, "minimum_observations"), Verdict::Blocked);
}

#[test]
fn f25_unstarted_or_missing_fault_does_not_count() {
    for missing in [true, false] {
        let stats = assess_observation(
            Row::Row819,
            "retire_paused",
            CaseClass::Fault,
            &[("api", &[49_000_000; 3]), ("full", &[25_000_000_000; 3])],
            |index, sample| {
                if index == 2 {
                    sample.execution = Execution::NotStarted;
                }
                !missing || index != 2
            },
        );
        assert_eq!(verdict(&stats[0], "minimum_observations"), Verdict::Blocked);
        assert_eq!(
            verdict(
                &stats[0],
                if missing {
                    "missing_sample.case-3"
                } else {
                    "execution_incomplete.case-3"
                }
            ),
            Verdict::Blocked
        );
    }
    agent_authority::report_unavailable_fault_trials();
}

pub(super) fn empty_bundle(purpose: crate::alv2::types::Purpose) -> evidence::EvidenceBundle {
    let mut manifest = fixture::manifest();
    manifest.purpose = purpose;
    let cases = super::coverage::registered_cases();
    let case = &mut manifest.cases[0];
    let spec = cases
        .iter()
        .find(|spec| spec.row == case.row_id && spec.variant == case.variant.as_str())
        .unwrap();
    case.population = fixture::id(spec.population);
    evidence::EvidenceBundle {
        manifest,
        manifest_sha256: evidence::digest(b"fixture manifest"),
        samples: vec![],
        faults: vec![],
        reconciliation: vec![],
        input_digests: vec![],
    }
}

#[test]
fn f27_warmup_and_realism_cannot_replace_an_sla_trial() {
    use crate::alv2::types::Purpose;

    let root = tempfile::tempdir().unwrap();
    let mut bundle = empty_bundle(Purpose::RowDiagnostic);
    let mut seen = observations(
        &bundle.manifest,
        &bundle.manifest_sha256,
        Row::Row814,
        "turn_admit",
        CaseClass::Sla,
        &[("e2e", &[20_000_000; 100])],
    );
    let (sla, sample) = seen.last_mut().unwrap();
    sla.class = CaseClass::Warmup;
    sample.class = CaseClass::Warmup;
    let (mut realism, mut sample) = seen.last().unwrap().clone();
    realism.case_id = fixture::id("realism-case");
    realism.class = CaseClass::Realism;
    sample.case_id = realism.case_id.clone();
    sample.sample_id = fixture::id("realism-sample");
    sample.class = realism.class;
    seen.push((realism, sample));
    (bundle.manifest.cases, bundle.samples) = seen.into_iter().unzip();

    let report = super::report::compute(root.path(), &bundle).unwrap();
    let row = report
        .rows
        .iter()
        .find(|row| row.row_id == Row::Row814)
        .unwrap();
    let stats = row
        .populations
        .iter()
        .find(|stats| stats.population.as_str() == "turn_admit" && stats.metric.as_str() == "e2e")
        .unwrap();
    assert_eq!(stats.n_planned.get(), 99);
    assert_eq!(stats.n.get(), 99);
    assert_eq!(stats.n_warmup.get(), 1);
    assert_eq!(stats.n_missing.get(), 0);
    assert_eq!(stats.p95_ns.unwrap().get(), 20_000_000);
    assert_eq!(verdict(stats, "minimum_observations"), Verdict::Blocked);
}
