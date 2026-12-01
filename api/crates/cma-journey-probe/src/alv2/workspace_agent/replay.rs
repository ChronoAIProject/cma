use super::{catalog::rules, Rejection};
use crate::alv2::{
    idempotency::{
        check_operation_replay, project_operation_replay, read_replay_projection, Issue,
        ReplayExpectation,
    },
    types::{CaseClass, Id, OperationResult, PlanCase, Row},
};
use std::path::Path;

const PREFIX: &str = "operation_replay_";

pub(crate) struct ReplayAssessment {
    pub(crate) variant: &'static str,
    pub(crate) sample_ids: Vec<Id>,
    pub(crate) verdict: Result<(), Rejection>,
}

pub(crate) fn assess_replays(
    bundle: &Path,
    cases: &[PlanCase],
    results: &[OperationResult],
    row: Row,
) -> Vec<ReplayAssessment> {
    let mut assessments = Vec::new();
    for rule in rules() {
        let spec = rule.spec;
        if spec.row != row || spec.class != CaseClass::Conformance {
            continue;
        }
        let members: Vec<_> = results
            .iter()
            .filter(|result| {
                result.sample.row == row && result.sample.variant.as_str() == spec.variant
            })
            .collect();
        let verdict = assess_group(bundle, cases, &members, spec.variant);
        assessments.push(ReplayAssessment {
            variant: spec.variant,
            sample_ids: members
                .iter()
                .map(|member| member.sample.sample_id.clone())
                .collect(),
            verdict,
        });
    }
    assessments
}

fn assess_group(
    bundle: &Path,
    cases: &[PlanCase],
    results: &[&OperationResult],
    variant: &'static str,
) -> Result<(), Rejection> {
    let suffix = variant
        .strip_prefix(PREFIX)
        .ok_or(Rejection::Contradicted("operation_replay_variant"))?;
    let (terminal_state, durable_deadline) = match suffix {
        "workspace_create" | "agent_create" | "agent_restart" => ("ready", true),
        "workspace_delete_active" | "workspace_delete_paused" => ("removed", true),
        "turn_admit" => ("admitted", false),
        "turn_interrupt" => ("interrupted", true),
        "agent_stop" => ("stopped", true),
        "agent_delete" | "agent_delete_paused" => ("deleted", true),
        _ => return Err(Rejection::Contradicted("operation_replay_variant")),
    };
    let expected = ReplayExpectation {
        suffix,
        durable_deadline,
        terminal_state,
        superseded: false,
        effect_count: 1,
        needs_stale_authority: true,
        followup_terminal_state: None,
    };
    let bytes = results
        .iter()
        .map(|result| read_replay_projection(bundle, result))
        .collect::<Result<Vec<_>, _>>()
        .map_err(rejection)?;
    let trials = results
        .iter()
        .zip(&bytes)
        .map(|(result, bytes)| project_operation_replay(result, bytes))
        .collect::<Result<Vec<_>, _>>()
        .map_err(rejection)?;
    check_operation_replay(cases, &expected, &trials)
        .map(|_| ())
        .map_err(rejection)
}

fn rejection(issue: Issue) -> Rejection {
    match issue {
        Issue::Missing(key) => Rejection::Missing(key),
        Issue::Contradiction(key) => Rejection::Contradicted(key),
    }
}
