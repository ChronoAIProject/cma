use super::{coverage, timing};
use crate::alv2::{
    evidence::{self, tests as fixture},
    types::{
        CaseClass, Event, Execution, Measure, MeasureUnit, PlanCase, Row, Source, Stats, Verdict,
    },
};

fn turn_admit_values(bound: u128) -> Stats {
    let mut manifest = fixture::manifest();
    let now = fixture::stamp("runner", "2026-01-01T00:00:00Z", Some(100), 1);
    let witness = fixture::witness("runner", Source::Runner);
    let population = fixture::id("turn_admit");
    let fake_manifest_sha = evidence::digest(b"fixture");
    let cases: Vec<_> = (1..=100)
        .map(|ordinal| {
            let case = PlanCase {
                case_id: timing::id(format!("case-{ordinal}")),
                row_id: Row::Row814,
                variant: population.clone(),
                population: population.clone(),
                class: CaseClass::Sla,
                fixture_id: fixture::id("fixture"),
                ordinal: fixture::uint(ordinal),
                max_observation_ns: fixture::ns(60_000_000),
                expected_fault_kinds: Vec::new(),
                scenario_offset_tolerance_ns: fixture::ns(0),
                max_observation_gap_ns: fixture::ns(0),
            };
            let mut sample = evidence::sample_for_case(
                &manifest,
                &fake_manifest_sha,
                &case,
                timing::id(format!("sample-{ordinal}")),
                &now,
                Execution::Completed,
                fixture::id("observed"),
            )
            .unwrap();
            let elapsed = match ordinal {
                1..=94 => 20_000_000,
                95 => bound,
                _ => 41_000_000,
            };
            let mut later = now.clone();
            later.mono_ns = Some(fixture::ns(100 + elapsed));
            sample.measurements.insert(
                "e2e".into(),
                Measure {
                    value: fixture::ns(20_000_000),
                    unit: MeasureUnit::Ns,
                    start: Event {
                        at: now.clone(),
                        witness: witness.clone(),
                    },
                    end: Event {
                        at: later,
                        witness: witness.clone(),
                    },
                    witness: witness.clone(),
                },
            );
            (case, sample)
        })
        .collect();
    manifest.clocks = vec![fixture::clock("runner", Source::Runner)];
    let requirement = coverage::requirement(Row::Row814);
    let variant = requirement
        .variants
        .iter()
        .find(|variant| variant.name == "turn_admit")
        .unwrap();
    let plans = cases
        .iter()
        .map(|(case, sample)| (case, Some(sample)))
        .collect::<Vec<_>>();
    timing::assess(
        &population,
        &variant.measurements[0],
        &plans,
        &manifest.clocks,
        100,
        0,
    )
}

#[test]
fn report_recomputes_thresholds_and_provenance() {
    let measured = turn_admit_values(40_000_001);
    assert_eq!(measured.n.get(), 100);
    assert_eq!(measured.p95_ns.unwrap().get(), 40_000_001);
    assert_eq!(measured.p95_ms, Some(40.0));
    assert_eq!(
        measured
            .checks
            .iter()
            .find(|check| check.check_id.as_str() == "p95")
            .unwrap()
            .verdict,
        Verdict::Fail
    );
}
