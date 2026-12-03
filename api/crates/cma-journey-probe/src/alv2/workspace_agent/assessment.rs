use super::{
    authority,
    catalog::{rules, Mark},
    predicates::{observe, require, Check, Rejection},
};
use crate::alv2::{evidence::sample_latency, types::*};

pub(super) struct Evidence<'a> {
    pub(super) result: &'a OperationResult,
    pub(super) clocks: &'a [Clock],
}

impl Evidence<'_> {
    pub(super) fn fact(&self, key: &str) -> Option<&FactValue> {
        self.result.sample.facts.get(key).map(|fact| &fact.value)
    }

    pub(super) fn id(&self, key: &str) -> Option<&str> {
        match self.fact(key)? {
            FactValue::Id(value) => Some(value.as_str()),
            _ => None,
        }
    }

    pub(super) fn count(&self, key: &str) -> Option<u64> {
        match self.fact(key)? {
            FactValue::Int(value) => u64::try_from(value.get()).ok(),
            _ => None,
        }
    }

    pub(super) fn boolean(&self, key: &str) -> Option<bool> {
        match self.fact(key)? {
            FactValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn event(&self, key: &'static str) -> Result<&Event, Rejection> {
        observe(self.result.sample.events.get(key), key)
    }

    pub(super) fn count_is(&self, key: &'static str, value: u64) -> Check {
        require(observe(self.count(key), key)? == value, key)
    }

    pub(super) fn flag_is(&self, key: &'static str, value: bool) -> Check {
        require(observe(self.boolean(key), key)? == value, key)
    }

    pub(super) fn state_is(&self, key: &'static str, state: &str) -> Check {
        require(observe(self.id(key), key)? == state, key)
    }

    pub(super) fn ns(&self, key: &'static str) -> Result<u128, Rejection> {
        let measure = observe(self.result.sample.measurements.get(key), key)?;
        let elapsed = sample_latency(&measure.start.at, &measure.end.at, self.clocks)
            .map_err(|_| Rejection::Contradicted(key))?;
        require(elapsed.upper_ns >= 0, key)?;
        if elapsed.lower_ns < 0 {
            return Err(Rejection::Missing(key));
        }
        let upper = elapsed.upper_ns.unsigned_abs();
        require(upper == measure.value.get(), key)?;
        Ok(upper)
    }

    pub(super) fn interval(
        &self,
        key: &'static str,
        start: &'static str,
        end: &'static str,
    ) -> Result<u128, Rejection> {
        let measure = observe(self.result.sample.measurements.get(key), key)?;
        require(
            &measure.start == self.event(start)? && &measure.end == self.event(end)?,
            key,
        )?;
        self.ns(key)
    }

    pub(super) fn record(
        &self,
        role: SubjectRole,
        domain: Domain,
        stage: Stage,
    ) -> Option<&Reconcile> {
        let subject = self.subject(role).ok()?;
        self.record_for(subject, domain, stage)
    }

    pub(super) fn subject(&self, role: SubjectRole) -> Result<&Subject, Rejection> {
        let mut subjects = self
            .result
            .sample
            .subjects
            .iter()
            .filter(|subject| subject.role == role);
        let subject = observe(subjects.next(), "subject_identity")?;
        require(subjects.next().is_none(), "subject_identity")?;
        Ok(subject)
    }

    pub(super) fn record_for(
        &self,
        subject: &Subject,
        domain: Domain,
        stage: Stage,
    ) -> Option<&Reconcile> {
        self.result.reconciliation.iter().find(|record| {
            record.subject_ref == subject.subject_ref
                && record.authority == domain
                && record.stage == stage
        })
    }
}

pub(crate) fn assess(
    case: &PlanCase,
    result: &OperationResult,
    clocks: &[Clock],
) -> Vec<Rejection> {
    let evidence = Evidence { result, clocks };
    let Some(rule) = rules().iter().find(|rule| {
        let spec = rule.spec;
        spec.row == case.row_id && spec.variant == case.variant.as_str() && spec.class == case.class
    }) else {
        return vec![Rejection::Contradicted("unknown_workspace_agent_case")];
    };
    let sample = &result.sample;
    if sample.case_id != case.case_id
        || sample.fixture_id != case.fixture_id
        || sample.variant != case.variant
        || sample.population != case.population
        || sample.class != case.class
        || sample.row != case.row_id
    {
        return vec![Rejection::Contradicted("workspace_agent_case_identity")];
    }
    if sample.execution != Execution::Completed {
        return vec![match sample.execution {
            Execution::Failed | Execution::Timeout => Rejection::Contradicted("case_execution"),
            _ => Rejection::Missing("case_execution"),
        }];
    }
    let mut checks = vec![
        authority::coverage(&evidence, case),
        authority::unaffected(&evidence, case),
    ];
    for kind in rule.spec.expected_fault_kinds {
        checks.push(
            observe(
                result.faults.iter().find(|fault| {
                    fault.kind == *kind
                        && fault.status == FaultStatus::Observed
                        && fault.observed.is_some()
                        && !fault.evidence_refs.is_empty()
                        && fault.fixture_ref == case.fixture_id
                }),
                "required_fixture_receipt",
            )
            .map(|_| ()),
        );
    }
    let latency = rule.latency.or_else(|| {
        (case.class == CaseClass::Realism)
            .then(|| {
                rules().iter().find(|rule| {
                    rule.spec.row == case.row_id
                        && rule.spec.variant == case.variant.as_str()
                        && rule.spec.class == CaseClass::Sla
                })
            })
            .flatten()
            .and_then(|rule| rule.latency)
    });
    if let Some(latency) = latency {
        checks.push(latency_check(
            &evidence,
            "e2e",
            latency.start,
            latency.end,
            latency.cap_ms,
        ));
    }
    if case.class == CaseClass::Realism {
        checks.push(authority::live_conversation(&evidence));
    }
    checks.push(super::row_checks::check(
        &evidence,
        case,
        rule.scenario_offset_ms,
    ));
    checks.into_iter().filter_map(Result::err).collect()
}

pub(crate) fn assess_manifest(
    manifest: &Manifest,
    case: &PlanCase,
    result: &OperationResult,
) -> Vec<Rejection> {
    let clocks: Vec<_> = manifest
        .clocks
        .iter()
        .chain(&result.sample.observed_clocks)
        .cloned()
        .collect();
    let mut checks = assess(case, result, &clocks);
    if case.class == CaseClass::Realism {
        let fixture = manifest
            .fixtures
            .iter()
            .find(|fixture| fixture.fixture_id == case.fixture_id);
        match fixture {
            Some(fixture) if authority::live_fixture(fixture, result) => {}
            Some(_) => checks.push(Rejection::Contradicted("authorized_live_model_fixture")),
            None => checks.push(Rejection::Missing("authorized_live_model_fixture")),
        }
    }
    checks
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Population {
    pub(crate) p50_ns: u128,
    pub(crate) p95_ns: u128,
    pub(crate) max_ns: u128,
}

#[cfg(test)]
pub(crate) fn assess_population(
    variant: &str,
    measured_ns: &[u128],
) -> Result<Population, Rejection> {
    let rule = observe(
        rules()
            .iter()
            .find(|rule| rule.spec.variant == variant && rule.spec.class == CaseClass::Sla),
        "sla_rule",
    )?;
    let latency = rule.latency.expect("SLA cases carry timing");
    if let Some(cap) = latency.cap_ms {
        require(
            measured_ns
                .iter()
                .all(|elapsed| *elapsed <= u128::from(cap) * 1_000_000),
            "operation_cap",
        )?;
    }
    if measured_ns.is_empty() || measured_ns.len() < usize::from(rule.minimum_trials) {
        return Err(Rejection::Missing("sla_population"));
    }
    let mut measured = measured_ns.to_vec();
    measured.sort_unstable();
    let rank = |percent: usize| measured[(measured.len() * percent).div_ceil(100) - 1];
    let observed = Population {
        p50_ns: rank(50),
        p95_ns: rank(95),
        max_ns: measured[measured.len() - 1],
    };
    if let Some(p50) = latency.p50_ms {
        require(observed.p50_ns <= u128::from(p50) * 1_000_000, "p50")?;
    }
    if let Some(p95) = latency.p95_ms {
        require(observed.p95_ns <= u128::from(p95) * 1_000_000, "p95")?;
    }
    Ok(observed)
}

fn mark(mark: Mark) -> &'static str {
    match mark {
        Mark::Dispatch => "dispatch",
        Mark::WorkspaceReady
        | Mark::WorkspaceRemoved
        | Mark::AgentStoppedAndQuiescent
        | Mark::AgentDeleted => "terminal",
        Mark::AgentReady => "agent_ready",
        Mark::DurableAdmitted => "durable_admitted",
        Mark::InterruptDispatch => "interrupt_dispatch",
        Mark::TurnInterruptedAndReady => "turn_interrupted",
    }
}

pub(super) fn latency_check(
    e: &Evidence<'_>,
    name: &'static str,
    start: Mark,
    end: Mark,
    cap: Option<u64>,
) -> Check {
    let start = e.event(mark(start))?;
    let end_event = e.event(mark(end))?;
    let measure = observe(e.result.sample.measurements.get(name), name)?;
    require(&measure.start == start, name)?;
    if end == Mark::TurnInterruptedAndReady {
        let ready = e.event("agent_ready")?;
        let other = if &measure.end == end_event {
            ready
        } else {
            require(&measure.end == ready, name)?;
            end_event
        };
        let order = sample_latency(&other.at, &measure.end.at, e.clocks)
            .map_err(|_| Rejection::Contradicted(name))?;
        require(order.upper_ns >= 0, name)?;
        if order.lower_ns < 0 {
            return Err(Rejection::Missing("later_interrupt_terminal"));
        }
    } else {
        require(&measure.end == end_event, name)?;
    }
    let ns = e.ns(name)?;
    if let Some(cap) = cap {
        require(ns <= u128::from(cap) * 1_000_000, "operation_cap")?;
    }
    Ok(())
}

pub(super) fn verdict(value: Verdict, check: &'static str) -> Check {
    match value {
        Verdict::Pass => Ok(()),
        Verdict::Blocked => Err(Rejection::Missing(check)),
        Verdict::Fail => Err(Rejection::Contradicted(check)),
    }
}
