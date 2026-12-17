use super::catalog::{self, Class, Row as RequiredRow};
use super::Scope;
use crate::alv2::{
    create, idempotency, multireplica, sandbox,
    types::{CaseClass, CaseSpec, Manifest, PlanCase, Purpose, Row, Verdict},
    workspace_agent,
};
use std::collections::BTreeMap;

pub(super) const ROW_IDS: [Row; 19] = [
    Row::Row811A,
    Row::Row811B,
    Row::Row812,
    Row::Row813,
    Row::Row814,
    Row::Row815,
    Row::Row816,
    Row::Row817,
    Row::Row818,
    Row::Row819,
    Row::Row821,
    Row::Row822,
    Row::Row823,
    Row::Row824,
    Row::Row831,
    Row::Row832,
    Row::Row833,
    Row::Row834,
    Row::Row835,
];

pub(super) fn requirement(row: Row) -> &'static RequiredRow {
    let index = ROW_IDS
        .iter()
        .position(|id| *id == row)
        .expect("canonical row");
    catalog::ROWS[index]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Issue {
    InvalidScope,
    MissingRegistration,
    DuplicateRegistration,
    UnregisteredCase,
    InvalidPopulation,
    MissingPopulation,
    MissingRealism,
    InsufficientCases,
    MissingFaultKind,
}

impl Issue {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::InvalidScope => "unexpected qualification scope",
            Self::MissingRegistration => "required scenario runner unavailable",
            Self::DuplicateRegistration => "duplicate scenario runner registration",
            Self::UnregisteredCase => "planned case was not registered",
            Self::InvalidPopulation => "unexpected qualification population",
            Self::MissingPopulation => "missing planned population",
            Self::MissingRealism => "missing planned realism case",
            Self::InsufficientCases => "insufficient planned cases",
            Self::MissingFaultKind => "planned fixture or fault coverage differs",
        }
    }

    pub(super) fn verdict(self) -> Verdict {
        match self {
            Self::InvalidScope
            | Self::DuplicateRegistration
            | Self::UnregisteredCase
            | Self::InvalidPopulation => Verdict::Fail,
            Self::MissingRegistration
            | Self::MissingPopulation
            | Self::MissingRealism
            | Self::InsufficientCases
            | Self::MissingFaultKind => Verdict::Blocked,
        }
    }

    pub(super) fn code(self) -> &'static str {
        match self {
            Self::InvalidScope => "invalid_plan_scope",
            Self::DuplicateRegistration => "duplicate_case_registration",
            Self::UnregisteredCase => "unregistered_case",
            Self::InvalidPopulation => "invalid_population",
            Self::MissingRegistration => "missing_case_registration",
            Self::MissingPopulation => "missing_planned_population",
            Self::MissingRealism => "missing_planned_realism",
            Self::InsufficientCases => "insufficient_planned_cases",
            Self::MissingFaultKind => "missing_planned_fault",
        }
    }
}

pub(super) fn registered_cases() -> Vec<CaseSpec> {
    let mut registered = create::cases();
    registered.extend(sandbox::cases());
    registered.extend(workspace_agent::cases());
    registered.extend(idempotency::cases());
    registered.extend(multireplica::cases());
    registered
}

pub(super) fn validate(
    manifest: &Manifest,
    scope: &Scope,
    registered: &[CaseSpec],
) -> Result<(), Issue> {
    let mut groups = BTreeMap::<(Row, &str, CaseClass), &CaseSpec>::new();
    for spec in registered {
        if groups
            .insert((spec.row, spec.variant, spec.class), spec)
            .is_some()
        {
            return Err(Issue::DuplicateRegistration);
        }
    }
    let selected = match (scope, manifest.purpose) {
        (Scope::All, Purpose::FullGate) => ROW_IDS.as_slice(),
        (Scope::Row(row), Purpose::RowDiagnostic) => {
            let index = catalog::ROWS
                .iter()
                .position(|required| required.id == row.id)
                .ok_or(Issue::InvalidScope)?;
            &ROW_IDS[index..=index]
        }
        _ => return Err(Issue::InvalidScope),
    };
    let mut populations = BTreeMap::new();
    for case in &manifest.cases {
        if !selected.contains(&case.row_id) {
            return Err(Issue::InvalidScope);
        }
        if case.class == CaseClass::Warmup {
            continue;
        }
        let spec = groups
            .get(&(case.row_id, case.variant.as_str(), case.class))
            .ok_or(Issue::UnregisteredCase)?;
        if !same_population(case, spec) {
            return Err(Issue::InvalidPopulation);
        }
        if !spec
            .expected_fault_kinds
            .iter()
            .all(|kind| case.expected_fault_kinds.contains(kind))
        {
            return Err(Issue::MissingFaultKind);
        }
        *populations
            .entry((
                case.row_id,
                case.variant.as_str(),
                case.class,
                case.population.as_str(),
            ))
            .or_insert(0_usize) += 1;
    }

    for &id in selected {
        let row = requirement(id);
        for required in row.variants {
            let matching: Vec<_> = groups
                .iter()
                .filter(|((row, name, class), _)| {
                    *row == id && *name == required.name && matches_class(*class, required.class)
                })
                .map(|(_, spec)| **spec)
                .collect();
            let [spec] = matching.as_slice() else {
                return Err(if matching.is_empty() {
                    Issue::MissingRegistration
                } else {
                    Issue::DuplicateRegistration
                });
            };
            let registered_faults = spec
                .expected_fault_kinds
                .iter()
                .map(|kind| serde_json::to_value(kind).expect("known fault kind"))
                .collect::<Vec<_>>();
            if required
                .fault_kinds
                .iter()
                .any(|kind| !registered_faults.contains(&serde_json::json!(kind)))
            {
                return Err(Issue::MissingFaultKind);
            }
            check_counts(&populations, spec, required.minimum_cases)?;
        }
        for operation in row.replay_operations {
            let variant = format!("operation_replay_{operation}");
            let spec = groups
                .get(&(id, variant.as_str(), CaseClass::Conformance))
                .ok_or(Issue::MissingRegistration)?;
            check_counts(&populations, spec, catalog::MIN_TRIALS)?;
        }
        let realism: usize = populations
            .iter()
            .filter(|((row, _, class, _), _)| *row == id && *class == CaseClass::Realism)
            .map(|(_, count)| *count)
            .sum();
        if realism < catalog::MIN_REALISM_CASES {
            return Err(Issue::MissingRealism);
        }
    }
    Ok(())
}

fn same_population(case: &PlanCase, spec: &CaseSpec) -> bool {
    let observed = case.population.as_str();
    observed == spec.population
        || observed
            .strip_prefix(spec.population)
            .is_some_and(|suffix| {
                [".", "_", ":", "-"]
                    .iter()
                    .any(|delimiter| suffix.starts_with(*delimiter) && suffix.len() > 1)
            })
}

pub(super) fn matches_class(class: CaseClass, required: Class) -> bool {
    match required {
        Class::Sla => class == CaseClass::Sla,
        Class::FaultOrConformance => matches!(class, CaseClass::Fault | CaseClass::Conformance),
        Class::Workload => class == CaseClass::Workload,
        Class::Conformance => class == CaseClass::Conformance,
    }
}

fn check_counts(
    populations: &BTreeMap<(Row, &str, CaseClass, &str), usize>,
    spec: &CaseSpec,
    minimum: usize,
) -> Result<(), Issue> {
    let mut counts = populations
        .iter()
        .filter_map(|((row, variant, class, _), count)| {
            (*row == spec.row && *variant == spec.variant && *class == spec.class).then_some(*count)
        })
        .peekable();
    if counts.peek().is_none() {
        return Err(Issue::MissingPopulation);
    }
    if counts.any(|count| count < minimum) {
        return Err(Issue::InsufficientCases);
    }
    Ok(())
}
