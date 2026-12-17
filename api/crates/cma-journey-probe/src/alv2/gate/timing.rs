use super::catalog::Measurement;
use crate::alv2::{
    evidence::{sample_latency, Elapsed, Error},
    reconcile::combine,
    types::{
        AttemptOutcome, CaseClass, Check, CheckOperator, Clock, Execution, FactValue, Id, Ns,
        PlanCase, Sample, Stats, UInt, Verdict,
    },
};

pub(super) fn assess(
    population: &Id,
    measurement: &Measurement,
    plans: &[(&PlanCase, Option<&Sample>)],
    clocks: &[Clock],
    minimum_completed: usize,
    warmups: usize,
) -> Stats {
    let mut times = Vec::new();
    let mut checks = Vec::new();
    let mut failed = 0;
    let mut missing = 0;
    let mut complete = 0;
    for (plan, sample) in plans {
        let Some(sample) = sample else {
            missing += 1;
            checks.push(case_check(plan, None, "missing_sample", Verdict::Blocked));
            continue;
        };
        let mut verdict = execution_verdict(sample);
        if verdict != Verdict::Pass {
            checks.push(case_check(
                plan,
                Some(sample),
                "execution_incomplete",
                verdict,
            ));
        }
        let Some(measure) = sample.measurements.get(measurement.key) else {
            missing += 1;
            failed += usize::from(verdict == Verdict::Fail);
            checks.push(case_check(
                plan,
                Some(sample),
                "missing_measurement",
                Verdict::Blocked,
            ));
            continue;
        };
        let sources = clocks
            .iter()
            .chain(&sample.observed_clocks)
            .cloned()
            .collect::<Vec<_>>();
        if sources.iter().enumerate().any(|(index, clock)| {
            sources[..index]
                .iter()
                .any(|prior| prior.id == clock.id && prior != clock)
        }) {
            checks.push(case_check(
                plan,
                Some(sample),
                "conflicting_clock_descriptor",
                Verdict::Fail,
            ));
            failed += 1;
            continue;
        }
        let elapsed = match sample_latency(&measure.start.at, &measure.end.at, &sources) {
            Ok(elapsed) if elapsed.upper_ns >= 0 && elapsed.lower_ns >= 0 => elapsed,
            Ok(elapsed) if elapsed.upper_ns < 0 => {
                checks.push(case_check(
                    plan,
                    Some(sample),
                    "reversed_elapsed",
                    Verdict::Fail,
                ));
                failed += 1;
                continue;
            }
            Ok(_) => {
                checks.push(case_check(
                    plan,
                    Some(sample),
                    "ambiguous_elapsed",
                    Verdict::Blocked,
                ));
                failed += usize::from(verdict == Verdict::Fail);
                continue;
            }
            Err(Error::Invalid("unknown clock")) => {
                checks.push(case_check(
                    plan,
                    Some(sample),
                    "missing_clock_descriptor",
                    Verdict::Blocked,
                ));
                failed += usize::from(verdict == Verdict::Fail);
                continue;
            }
            Err(_) => {
                checks.push(case_check(
                    plan,
                    Some(sample),
                    "invalid_clock",
                    Verdict::Fail,
                ));
                failed += 1;
                continue;
            }
        };
        times.push(elapsed.upper_ns as u128);
        complete += usize::from(verdict == Verdict::Pass);
        let maximum = if measurement.max_exclusive {
            CheckOperator::Lt
        } else {
            CheckOperator::Le
        };
        for (rule, op, bounds) in [
            ("max", maximum, measurement.max_ns),
            ("min", CheckOperator::Ge, measurement.min_ns),
        ] {
            let Some(bound) = bounds else {
                continue;
            };
            let actual = bound_value(elapsed, op);
            let passed = match op {
                CheckOperator::Lt => actual < u128::from(bound),
                CheckOperator::Le => actual <= u128::from(bound),
                CheckOperator::Ge => actual >= u128::from(bound),
                _ => unreachable!("time value has a bound"),
            };
            let cap = if passed { Verdict::Pass } else { Verdict::Fail };
            checks.push(Check {
                check_id: id(format!("{rule}.{}", plan.case_id.as_str())),
                rule_ref: id(format!("time.{}.{}", measurement.key, rule)),
                operator: op,
                expected: Some(number(u128::from(bound))),
                observed: Some(number(actual)),
                unit: Some(id("ns")),
                verdict: cap,
                reason_code: id(if passed { "measured" } else { "bound_exceeded" }),
                sample_ids: vec![sample.sample_id.clone()],
                evidence_refs: [
                    &measure.start.witness.artifact,
                    &measure.end.witness.artifact,
                    &measure.witness.artifact,
                ]
                .into_iter()
                .cloned()
                .collect(),
            });
            verdict = combine([verdict, cap]);
        }
        failed += usize::from(verdict == Verdict::Fail);
    }

    times.sort_unstable();
    let p50 = nearest_rank(&times, 50);
    let p95 = nearest_rank(&times, 95);
    for (quantile, actual, bound) in [
        ("p50", p50, measurement.p50_max_ns),
        ("p95", p95, measurement.p95_max_ns),
    ] {
        let Some(bound) = bound else {
            continue;
        };
        let comparison = actual.map(|actual| actual <= u128::from(bound));
        let (verdict, reason) = match comparison {
            Some(false) => (Verdict::Fail, "quantile_exceeded"),
            Some(true) if complete >= minimum_completed => (Verdict::Pass, "measured"),
            _ => (Verdict::Blocked, "insufficient_observations"),
        };
        checks.push(Check {
            check_id: id(quantile),
            rule_ref: id(format!("time.{}.{}", measurement.key, quantile)),
            operator: CheckOperator::Le,
            expected: Some(number(u128::from(bound))),
            observed: actual.map(number),
            unit: Some(id("ns")),
            verdict,
            reason_code: id(reason),
            sample_ids: plans
                .iter()
                .filter_map(|(_, sample)| sample.map(|sample| sample.sample_id.clone()))
                .collect(),
            evidence_refs: Vec::new(),
        });
    }
    checks.push(Check {
        check_id: id("minimum_observations"),
        rule_ref: id("time.minimum_observations"),
        operator: CheckOperator::Ge,
        expected: Some(number(minimum_completed as u128)),
        observed: Some(number(complete as u128)),
        unit: Some(id("cases")),
        verdict: if complete >= minimum_completed {
            Verdict::Pass
        } else {
            Verdict::Blocked
        },
        reason_code: id(if complete >= minimum_completed {
            "measured"
        } else {
            "insufficient_observations"
        }),
        sample_ids: Vec::new(),
        evidence_refs: Vec::new(),
    });
    let min = times.first().copied();
    let max = times.last().copied();
    Stats {
        population: population.clone(),
        metric: id(measurement.key),
        n_planned: count(plans.len()),
        n: count(times.len()),
        n_failed: count(failed),
        n_missing: count(missing),
        n_warmup: count(warmups),
        p50_ns: p50.map(ns),
        p95_ns: p95.map(ns),
        max_ns: max.map(ns),
        min_ns: min.map(ns),
        p50_ms: p50.map(display_ms),
        p95_ms: p95.map(display_ms),
        max_ms: max.map(display_ms),
        min_ms: min.map(display_ms),
        checks,
    }
}

pub(super) fn execution_verdict(sample: &Sample) -> Verdict {
    let execution = match sample.execution {
        Execution::Completed => Verdict::Pass,
        Execution::Failed | Execution::Timeout => Verdict::Fail,
        Execution::Unknown | Execution::NotStarted | Execution::Skipped => Verdict::Blocked,
    };
    if sample.class != CaseClass::Sla {
        return execution;
    }
    combine(
        std::iter::once(execution).chain(sample.attempts.iter().map(
            |attempt| match attempt.outcome {
                AttemptOutcome::TransportError
                | AttemptOutcome::Timeout
                | AttemptOutcome::Cancelled => Verdict::Fail,
                AttemptOutcome::Unknown => Verdict::Blocked,
                AttemptOutcome::Response => Verdict::Pass,
            },
        )),
    )
}

fn case_check(
    plan: &PlanCase,
    sample: Option<&Sample>,
    reason: &'static str,
    verdict: Verdict,
) -> Check {
    Check {
        check_id: id(format!("{reason}.{}", plan.case_id.as_str())),
        rule_ref: id("time.case_evidence"),
        operator: CheckOperator::Complete,
        expected: Some(FactValue::Bool(true)),
        observed: sample.map(|_| FactValue::Bool(false)),
        unit: None,
        verdict,
        reason_code: id(reason),
        sample_ids: sample
            .iter()
            .map(|sample| sample.sample_id.clone())
            .collect(),
        evidence_refs: sample
            .iter()
            .flat_map(|sample| sample.raw_refs.iter().cloned())
            .collect(),
    }
}

fn bound_value(elapsed: Elapsed, operator: CheckOperator) -> u128 {
    if matches!(operator, CheckOperator::Lt | CheckOperator::Le) {
        elapsed.upper_ns as u128
    } else {
        elapsed.lower_ns as u128
    }
}

fn nearest_rank(times: &[u128], percentile: usize) -> Option<u128> {
    let rank = (times.len() * percentile).div_ceil(100).checked_sub(1)?;
    times.get(rank).copied()
}

fn display_ms(value: u128) -> f64 {
    ((value + 500) / 1_000) as f64 / 1_000.0
}

pub(super) fn id(value: impl Into<String>) -> Id {
    let value = value.into();
    match Id::new(value.clone()) {
        Ok(value) => value,
        Err(_) => Id::new(crate::alv2::evidence::digest(value.as_bytes()).as_str())
            .expect("digest identifier"),
    }
}

pub(super) fn count(value: usize) -> UInt {
    UInt::new(value as u64).expect("bounded evidence input")
}

fn number(value: u128) -> FactValue {
    FactValue::Id(id(value.to_string()))
}

fn ns(value: u128) -> Ns {
    Ns::new(value).expect("duration from bounded clock observations")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_nearest_rank_at_exact_bound() {
        let mut times = [20_000_000; 100];
        times[94] = 40_000_000;
        times[95..].fill(41_000_000);
        assert_eq!(nearest_rank(&[], 95), None);
        assert_eq!(nearest_rank(&times, 50), Some(20_000_000));
        assert_eq!(nearest_rank(&times, 95), Some(40_000_000));
        times[94] += 1;
        assert_eq!(nearest_rank(&times, 95), Some(40_000_001));
        assert_eq!(display_ms(times[94]), display_ms(40_000_000));
    }
}
