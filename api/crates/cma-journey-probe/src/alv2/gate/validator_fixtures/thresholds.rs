//! F02–F12: exact quantile, cap and strict-limit boundaries.
use super::*;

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
