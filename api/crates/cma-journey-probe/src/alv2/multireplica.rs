//! Table 8.2 checks over independently verified operator and client observations.
use std::collections::BTreeSet;

use super::{
    evidence,
    types::{CaseClass, CaseContext, CaseSpec, FaultKind, OperationResult, PlanCase, Row},
};

pub(crate) mod idle;
mod imported;
pub(crate) mod metric_artifact;
pub(crate) mod metrics;
pub(crate) mod mixed;
mod projection;
pub(crate) mod readiness;
mod recorded;
pub(crate) mod takeover;
pub(crate) mod workload;

pub(crate) use imported::validate_bundle_case;

pub(crate) const SECOND: u64 = 1_000_000_000;
const MIN_REPLICAS: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Workload {
    Roll5k,
    Startup50k,
    Mixed50,
    Idle100,
    Takeover20,
}

impl Workload {
    pub(crate) const fn variant(self) -> &'static str {
        match self {
            Self::Roll5k => "roll_5k",
            Self::Startup50k => "startup_50k",
            Self::Mixed50 => "mixed_50",
            Self::Idle100 => "idle_100",
            Self::Takeover20 => "takeover_20",
        }
    }

    pub(crate) const fn row(self) -> Row {
        match self {
            Self::Roll5k | Self::Startup50k => Row::Row821,
            Self::Mixed50 => Row::Row822,
            Self::Idle100 => Row::Row823,
            Self::Takeover20 => Row::Row824,
        }
    }

    const fn fault_kinds(self) -> &'static [FaultKind] {
        match self {
            Self::Roll5k => &[FaultKind::RollingRestart],
            Self::Takeover20 => &[FaultKind::AmAbruptLoss],
            _ => &[],
        }
    }
}

const WORKLOADS: [Workload; 5] = [
    Workload::Roll5k,
    Workload::Startup50k,
    Workload::Mixed50,
    Workload::Idle100,
    Workload::Takeover20,
];

pub(crate) fn cases() -> Vec<CaseSpec> {
    let workloads = WORKLOADS.map(|workload| CaseSpec {
        row: workload.row(),
        variant: workload.variant(),
        population: workload.variant(),
        class: CaseClass::Workload,
        expected_fault_kinds: workload.fault_kinds(),
    });
    workloads
        .into_iter()
        .chain(
            [Row::Row821, Row::Row822, Row::Row823, Row::Row824].map(|row| CaseSpec {
                row,
                variant: "live_model_realism",
                population: "live_model_realism",
                class: CaseClass::Realism,
                expected_fault_kinds: &[],
            }),
        )
        .collect()
}

/// Import the original operator case, including unsuccessful trial records.
/// The gate evaluates the case from its independent source observations.
pub(crate) fn run(case: &CaseSpec, context: &CaseContext<'_>) -> evidence::Result<OperationResult> {
    if !matches_plan(case, context.case) {
        return Err(evidence::Error::Invalid("multi-replica case scope"));
    }
    context.observe()
}

fn matches_plan(case: &CaseSpec, planned: &PlanCase) -> bool {
    let population = planned.population.as_str();
    planned.row_id == case.row
        && planned.variant.as_str() == case.variant
        && planned.class == case.class
        && (population == case.population
            || population
                .strip_prefix(case.population)
                .is_some_and(|suffix| suffix.starts_with('-') && suffix.len() > 1))
        && planned.expected_fault_kinds.as_slice() == case.expected_fault_kinds
        && cases().iter().any(|known| {
            known.row == case.row
                && known.variant == case.variant
                && known.class == case.class
                && known.population == case.population
                && known.expected_fault_kinds == case.expected_fault_kinds
        })
}

/// These row checks operate after the shared evidence reader has verified scope,
/// artifact digests, and source authority. Successful checks do not grant approval.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum CheckError {
    Blocked(&'static str),
    Failed(&'static str),
}

type Checked<T> = Result<T, CheckError>;

fn require(condition: bool, rule: &'static str) -> Checked<()> {
    condition.then_some(()).ok_or(CheckError::Failed(rule))
}

fn present<T>(input: Option<T>, source: &'static str) -> Checked<T> {
    input.ok_or(CheckError::Blocked(source))
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Process<'a> {
    pub(crate) replica: &'a str,
    pub(crate) incarnation: &'a str,
}

fn ready_replicas(processes: &[Process<'_>], minimum: usize) -> Checked<()> {
    let replicas: BTreeSet<_> = processes.iter().map(|process| process.replica).collect();
    let incarnations: BTreeSet<_> = processes
        .iter()
        .map(|process| process.incarnation)
        .collect();
    require(
        !replicas.contains("")
            && !incarnations.contains("")
            && replicas.len() == processes.len()
            && incarnations.len() == processes.len(),
        "duplicate_or_invalid_replica_identity",
    )?;
    if replicas.len() < minimum {
        return Err(CheckError::Blocked("ready_replica_inventory_incomplete"));
    }
    Ok(())
}

pub(crate) enum Observations<'a> {
    Readiness(readiness::Evidence<'a>),
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "8.2-2 is assessed from imported scoped records")
    )]
    Mixed(mixed::Evidence<'a>),
    Idle(idle::Evidence<'a>),
    Takeover(takeover::Evidence<'a>),
}

pub(crate) fn validate(case: Workload, evidence: Observations<'_>) -> Checked<()> {
    match (case, evidence) {
        (Workload::Roll5k | Workload::Startup50k, Observations::Readiness(input)) => {
            readiness::validate(case, input)
        }
        (Workload::Mixed50, Observations::Mixed(input)) => mixed::validate(input),
        (Workload::Idle100, Observations::Idle(input)) => idle::validate(input),
        (Workload::Takeover20, Observations::Takeover(input)) => takeover::validate(input),
        _ => Err(CheckError::Failed("incorrect_workload_evidence")),
    }
}

#[cfg(test)]
mod tests;
