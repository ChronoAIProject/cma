use super::{report::missing, timing};
use crate::alv2::{
    create, idempotency, multireplica,
    reconcile::{combine, scope_complete},
    sandbox,
    types::{CaseClass, Check, Manifest, OperationResult, PlanCase, Row, Verdict},
    workspace_agent,
};
use std::path::Path;

pub(super) fn assess(
    root: &Path,
    manifest: &Manifest,
    case: &PlanCase,
    result: &OperationResult,
    checks: &mut Vec<Check>,
) -> Verdict {
    let execution = timing::execution_verdict(&result.sample);
    if execution != Verdict::Pass || case.class == CaseClass::Warmup {
        return execution;
    }
    let scope = scope_complete(&result.sample, &result.reconciliation, &[]).verdict;
    if matches!(case.row_id, Row::Row811A | Row::Row811B) {
        let row_checks = create::validate_creation(result, &manifest.clocks);
        let verdict =
            combine(std::iter::once(scope).chain(row_checks.iter().map(|check| check.verdict)));
        checks.extend(row_checks);
        return verdict;
    }

    let findings = match case.row_id {
        Row::Row812 | Row::Row813 | Row::Row814 | Row::Row815 => {
            workspace_agent::assess_manifest(manifest, case, result)
                .into_iter()
                .map(|finding| match finding {
                    workspace_agent::Rejection::Missing(reason) => (Verdict::Blocked, reason),
                    workspace_agent::Rejection::Contradicted(reason) => (Verdict::Fail, reason),
                })
                .collect()
        }
        Row::Row816 | Row::Row817 | Row::Row818 | Row::Row819 => {
            sandbox_findings(root, manifest, case, result)
        }
        Row::Row821 | Row::Row822 | Row::Row823 | Row::Row824 => {
            let registered = multireplica::cases();
            let spec = registered.iter().find(|spec| {
                spec.row == case.row_id
                    && spec.variant == case.variant.as_str()
                    && spec.class == case.class
            });
            match spec
                .map(|spec| multireplica::validate_imported(root, manifest, spec, result, None))
            {
                Some(Ok(())) => Vec::new(),
                Some(Err(multireplica::CheckError::Blocked(reason))) => {
                    vec![(Verdict::Blocked, reason)]
                }
                Some(Err(multireplica::CheckError::Failed(reason))) => {
                    vec![(Verdict::Fail, reason)]
                }
                None => vec![(Verdict::Fail, "unregistered_multireplica_case")],
            }
        }
        Row::Row831 | Row::Row832 | Row::Row833 | Row::Row834 | Row::Row835 => {
            idempotency_findings(root, manifest, case, result)
        }
        _ => vec![(Verdict::Blocked, "scenario_validator_unavailable")],
    };
    let verdict =
        combine(std::iter::once(scope).chain(findings.iter().map(|(verdict, _)| *verdict)));
    for (index, (verdict, reason)) in findings.into_iter().enumerate() {
        let mut check = missing(&format!("{}.{}", case.case_id.as_str(), index));
        check.verdict = verdict;
        check.reason_code = timing::id(reason);
        check.sample_ids = vec![result.sample.sample_id.clone()];
        check.evidence_refs = result.sample.raw_refs.clone();
        checks.push(check);
    }
    verdict
}

fn sandbox_findings(
    root: &Path,
    manifest: &Manifest,
    case: &PlanCase,
    result: &OperationResult,
) -> Vec<(Verdict, &'static str)> {
    let definition = sandbox::definitions().iter().find(|definition| {
        definition.row == case.row_id
            && definition.variant == case.variant.as_str()
            && definition.class == case.class
    });
    let Some(definition) = definition else {
        return vec![(Verdict::Fail, "unregistered_sandbox_case")];
    };
    if sandbox::replay_expectation(definition).is_some() {
        // The row-level check verifies the independent trials together.
        return Vec::new();
    }

    use sandbox::Operation::{IdlePause, ManualPause, Retire};
    let findings = match definition.operation {
        ManualPause | IdlePause if case.class != CaseClass::Conformance => {
            sandbox::validate_imported_pause(definition, manifest, result, root)
        }
        Retire if matches!(case.class, CaseClass::Sla | CaseClass::Fault) => {
            let mut findings = vec![sandbox::Finding::Blocked(
                "retirement_semantic_observations",
            )];
            if let Err(finding) =
                sandbox::validate_imported_retirement_times(definition, manifest, result, root)
            {
                findings.push(finding);
            }
            findings
        }
        _ => vec![sandbox::Finding::Blocked("sandbox_semantic_observations")],
    };
    findings
        .into_iter()
        .map(|finding| match finding {
            sandbox::Finding::Failed(reason) => (Verdict::Fail, reason),
            sandbox::Finding::Blocked(reason) => (Verdict::Blocked, reason),
        })
        .collect()
}

fn idempotency_findings(
    root: &Path,
    manifest: &Manifest,
    case: &PlanCase,
    result: &OperationResult,
) -> Vec<(Verdict, &'static str)> {
    let registered = idempotency::cases();
    let spec = registered.iter().find(|spec| {
        spec.row == case.row_id && spec.variant == case.variant.as_str() && spec.class == case.class
    });
    let Some(spec) = spec else {
        return vec![(Verdict::Fail, "unregistered_conformance_case")];
    };
    match idempotency::validate_bundle_case(root, manifest, spec, result) {
        Ok(()) => Vec::new(),
        Err(idempotency::Issue::Contradiction(reason)) => vec![(Verdict::Fail, reason)],
        Err(idempotency::Issue::Missing(reason)) => vec![(Verdict::Blocked, reason)],
    }
}
