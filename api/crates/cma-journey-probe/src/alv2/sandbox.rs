//! Sandbox qualification catalog and predicates over scoped, independently sourced observations.

mod catalog;
mod recorded;
mod recorded_pause;
mod recorded_retirement;
mod recorded_transitions;
mod retirement;
mod timeline;
mod transitions;

pub use catalog::{cases, definitions, Case, Operation};
pub use recorded::{validate_imported_retirement_times, validate_imported_rollback};
#[cfg(test)]
pub(crate) use recorded_pause::tests::{pause_inventory_fixture, PauseInventoryMutation};
pub use recorded_pause::validate_imported_pause;
pub use recorded_retirement::validate_imported_retirement;
pub use recorded_transitions::validate_imported_transition;
pub use retirement::*;
pub use transitions::*;

use super::{
    evidence::{Error, Result as EvidenceResult},
    idempotency::{
        check_operation_replay, project_operation_replay, read_replay_projection, Issue,
        OperationReplay, ReplayExpectation,
    },
    reconcile::{self, DOMAINS},
    types::{
        CaseClass, CaseContext, CaseSpec, Domain, Execution, FaultStatus, Manifest,
        OperationResult, PlanCase, Stage, Verdict,
    },
};
use std::{path::Path, time::Duration};

pub(crate) const REVIVE_LIMIT_MS: u64 = 480_000;

/// Import the operator-observed attempt, including failed and unavailable attempts.
pub fn run(case: &CaseSpec, context: &CaseContext<'_>) -> EvidenceResult<OperationResult> {
    let plan = context.case;
    let declared = definitions().iter().find(|entry| {
        entry.row == case.row && entry.variant == case.variant && entry.class == case.class
    });
    let Some(declared) = declared else {
        return Err(Error::Invalid("unknown sandbox qualification case"));
    };
    if plan.row_id != case.row
        || plan.variant.as_str() != case.variant
        || plan.class != case.class
        || !declared
            .expected_fault_kinds
            .iter()
            .all(|kind| plan.expected_fault_kinds.contains(kind))
    {
        return Err(Error::Invalid("sandbox qualification plan mismatch"));
    }
    context.observe()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Finding {
    Failed(&'static str),
    Blocked(&'static str),
}

type Evaluation = Result<(), Finding>;

/// Expected terminal results for ordinary same-operation replay.
pub(crate) fn replay_expectation(case: &Case) -> Option<ReplayExpectation<'static>> {
    if case.class != CaseClass::Conformance {
        return None;
    }
    let suffix = case.variant.strip_prefix("operation_replay_")?;
    let terminal_state = match suffix {
        "pause_manual" | "pause_idle" => "paused",
        "revive_manual" | "revive_message" | "update_active" | "update_paused" => "active",
        "retire" => "retired",
        "account_erasure" => "completed",
        _ => return None,
    };
    Some(ReplayExpectation {
        suffix,
        durable_deadline: case.operation != Operation::EraseAccount,
        terminal_state,
        superseded: false,
        effect_count: 1,
        needs_stale_authority: case.operation != Operation::EraseAccount,
        followup_terminal_state: (case.operation == Operation::PausedUpdate).then_some("active"),
    })
}

/// Verify three independent replay groups for the exact case in the catalog.
pub(crate) fn validate_replay(
    case: &Case,
    planned_cases: &[PlanCase],
    expectation: &ReplayExpectation<'_>,
    trials: &[OperationReplay<'_>],
) -> Result<Vec<serde_json::Value>, Finding> {
    require(
        case.class == CaseClass::Conformance
            && case.variant.strip_prefix("operation_replay_") == Some(expectation.suffix),
        "sandbox_replay_case_identity",
    )?;
    check_operation_replay(planned_cases, expectation, trials).map_err(replay_finding)
}

/// Load and verify each replay against its own authorized sample and frozen plan.
pub(crate) fn validate_imported_replay(
    case: &Case,
    manifest: &Manifest,
    expectation: &ReplayExpectation<'_>,
    results: &[OperationResult],
    bundle_root: &Path,
) -> Result<Vec<serde_json::Value>, Finding> {
    for result in results {
        let sample = &result.sample;
        require(
            sample.row == case.row
                && sample.variant.as_str() == case.variant
                && sample.class == CaseClass::Conformance
                && sample.run_id == manifest.run_id,
            "sandbox_replay_case_identity",
        )?;
        match sample.execution {
            Execution::Completed => {}
            Execution::Failed | Execution::Timeout => {
                return Err(Finding::Failed("sandbox_case_execution"));
            }
            _ => return Err(Finding::Blocked("sandbox_case_execution")),
        }
    }
    let bytes = results
        .iter()
        .map(|result| read_replay_projection(bundle_root, result))
        .collect::<Result<Vec<_>, _>>()
        .map_err(replay_finding)?;
    let trials = results
        .iter()
        .zip(&bytes)
        .map(|(result, bytes)| project_operation_replay(result, bytes))
        .collect::<Result<Vec<_>, _>>()
        .map_err(replay_finding)?;
    validate_replay(case, &manifest.cases, expectation, &trials)
}

fn replay_finding(issue: Issue) -> Finding {
    match issue {
        Issue::Missing(rule) => Finding::Blocked(rule),
        Issue::Contradiction(rule) => Finding::Failed(rule),
    }
}

pub enum Observation<'a> {
    Pause(&'a Pause<'a>),
    Revive {
        transition: &'a Revive<'a>,
        invalid_child: Option<&'a str>,
    },
    ReviveTimeout(&'a ReviveTimeout<'a>),
    Update(&'a Update<'a>),
    PausedUpdateFirstTimeout {
        revive: &'a ReviveTimeout<'a>,
        followup_intent_cleared: bool,
        target_attempts: u64,
    },
    Retire {
        retirement: &'a Retirement<'a>,
        unavailable_runtime: bool,
        recreation: Option<&'a Recreation<'a>>,
        signed_ingress: Option<&'a SignedIngress<'a>>,
    },
    #[expect(
        dead_code,
        reason = "erasure catalog and outbox alert producer contracts are pending"
    )]
    Erase(&'a Erasure<'a>),
    #[expect(
        dead_code,
        reason = "erasure catalog and outbox alert producer contracts are pending"
    )]
    Outbox(&'a OutboxAlert<'a>),
}

/// Verify independently recorded scope and fixture reach together with the row predicate.
/// A semantic failure remains visible even when another observation is incomplete.
pub fn validate_recorded(
    case: &Case,
    result: &OperationResult,
    observation: Observation<'_>,
    compound_cap_resolved: bool,
) -> Vec<Finding> {
    let sample = &result.sample;
    if sample.row != case.row
        || sample.variant.as_str() != case.variant
        || sample.class != case.class
    {
        return vec![Finding::Failed("sandbox_case_identity")];
    }
    match sample.execution {
        Execution::Completed => {}
        Execution::Failed | Execution::Timeout => {
            return vec![Finding::Failed("sandbox_case_execution")];
        }
        _ => return vec![Finding::Blocked("sandbox_case_execution")],
    }

    let mut stages = vec![
        (Domain::M, Stage::Terminal),
        (Domain::R, Stage::Terminal),
        (Domain::K, Stage::Terminal),
    ];
    match case.variant {
        "revive_pending_timeout" | "revive_message_timeout" | "update_paused_first_timeout" => {
            stages.push((Domain::M, Stage::Followup));
        }
        "retire_bound_sandbox" => stages.push((Domain::G, Stage::Followup)),
        "retire_immediate_recreate" => {
            stages.extend(DOMAINS.map(|domain| (domain, Stage::Followup)));
        }
        "account_erasure" | "outbox_alert" => stages.push((Domain::M, Stage::Followup)),
        _ => {}
    }
    let scope = reconcile::scope_complete(sample, &result.reconciliation, &stages);
    let mut findings = Vec::new();
    match scope.verdict {
        Verdict::Pass => {}
        Verdict::Fail => findings.push(Finding::Failed("sandbox_independent_scope")),
        Verdict::Blocked => findings.push(Finding::Blocked("sandbox_independent_scope")),
    }
    for kind in case.expected_fault_kinds {
        if !result.faults.iter().any(|fault| {
            fault.kind == *kind
                && fault.status == FaultStatus::Observed
                && fault.sample_id == sample.sample_id
                && fault.case_id == sample.case_id
                && sample.fault_ids.contains(&fault.fault_id)
        }) {
            findings.push(Finding::Blocked("sandbox_operator_fault_receipt"));
        }
    }
    if let Err(finding) = validate(case, observation, compound_cap_resolved) {
        findings.push(finding);
    }
    findings
}

/// Evaluate observations after the common evidence reader verifies scope and provenance.
pub fn validate(
    case: &Case,
    observation: Observation<'_>,
    compound_cap_resolved: bool,
) -> Evaluation {
    use Operation::*;

    if case.class == CaseClass::Conformance {
        return Err(Finding::Blocked("operation_replay_witness"));
    }
    let fault = case.class == CaseClass::Fault;
    match (case.operation, case.variant, observation) {
        (ManualPause | IdlePause, _, Observation::Pause(pause)) => {
            check_pause(pause, case.operation == IdlePause, fault)
        }
        (ManualRevive, "revive_pending_timeout", Observation::ReviveTimeout(revive)) => {
            check_revive_timeout(revive, false)
        }
        (MessageRevive, "revive_message_timeout", Observation::ReviveTimeout(revive)) => {
            check_revive_timeout(revive, true)
        }
        (
            ManualRevive | MessageRevive,
            "revive_manual"
            | "revive_message"
            | "revive_original_after_release"
            | "revive_one_session_invalid",
            Observation::Revive {
                transition,
                invalid_child,
            },
        ) => {
            let invalid_child = if case.variant == "revive_one_session_invalid" {
                Some(invalid_child.ok_or(Finding::Blocked("revive_invalid_child_identity"))?)
            } else {
                None
            };
            check_revive(
                transition,
                case.variant == "revive_original_after_release",
                invalid_child,
            )
        }
        (
            PausedUpdate,
            "update_paused_first_timeout",
            Observation::PausedUpdateFirstTimeout {
                revive,
                followup_intent_cleared,
                target_attempts,
            },
        ) => check_paused_update_first_timeout(revive, followup_intent_cleared, target_attempts),
        (ActiveUpdate | PausedUpdate, variant, Observation::Update(update)) => {
            let expected = match variant {
                "update_active" | "update_paused" => UpdateOutcome::TargetActive,
                "update_bad_start" | "update_bad_handshake" | "update_paused_bad_target" => {
                    UpdateOutcome::OriginalActive
                }
                "update_old_image_timeout" => UpdateOutcome::FallbackPaused,
                _ => return Err(Finding::Blocked("sandbox_case_observation")),
            };
            check_update(
                update,
                case.operation == PausedUpdate,
                expected,
                compound_cap_resolved,
            )
        }
        (
            Retire,
            variant,
            Observation::Retire {
                retirement,
                unavailable_runtime,
                recreation,
                signed_ingress,
            },
        ) => {
            let predecessor = match variant {
                "retire_provisioning" => "provisioning",
                "retire_paused" => "paused",
                "retire_rotating" => "rotating",
                "retire_reviving" => "reviving",
                "retire_failed" => "failed",
                _ => "active",
            };
            check_retirement(retirement, predecessor, fault)?;
            match variant {
                "retire_unavailable" => {
                    require(unavailable_runtime, "retirement_runtime_unavailable")
                }
                "retire_immediate_recreate" => check_recreation(
                    retirement,
                    recreation.ok_or(Finding::Blocked("retirement_replacement_witness"))?,
                ),
                "retire_bound_sandbox" => check_signed_ingress(
                    retirement,
                    signed_ingress.ok_or(Finding::Blocked("retirement_signed_ingress_witness"))?,
                ),
                _ => Ok(()),
            }
        }
        (EraseAccount, _, Observation::Erase(erasure)) => check_erasure(erasure),
        (ObserveOutbox, _, Observation::Outbox(alert)) => check_outbox_alert(alert),
        _ => Err(Finding::Blocked("sandbox_case_observation")),
    }
}

fn require(condition: bool, rule: &'static str) -> Evaluation {
    if condition {
        Ok(())
    } else {
        Err(Finding::Failed(rule))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimeWindow {
    earliest_ns: i128,
    latest_ns: i128,
}

impl TimeWindow {
    /// Supply the conservative bounds from one common clock or an aligned pair.
    pub fn new(earliest_ns: i128, latest_ns: i128) -> Option<Self> {
        (earliest_ns <= latest_ns).then_some(Self {
            earliest_ns,
            latest_ns,
        })
    }

    fn before(self, next: Self, linked: bool, rule: &'static str) -> Evaluation {
        if next.latest_ns <= self.earliest_ns {
            return Err(Finding::Failed(rule));
        }
        if self.latest_ns < next.earliest_ns || linked {
            Ok(())
        } else {
            Err(Finding::Blocked(rule))
        }
    }

    fn elapsed_upper(self, end: Self, rule: &'static str) -> Result<Duration, Finding> {
        self.before(end, false, rule)?;
        let nanos = end
            .latest_ns
            .checked_sub(self.earliest_ns)
            .and_then(|nanos| u64::try_from(nanos).ok())
            .ok_or(Finding::Blocked(rule))?;
        Ok(Duration::from_nanos(nanos))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Elapsed {
    pub lower: Duration,
    pub upper: Duration,
}

impl Elapsed {
    fn within(self, lower: Duration, upper: Duration, rule: &'static str) -> Evaluation {
        require(
            self.lower <= self.upper && self.lower >= lower && self.upper <= upper,
            rule,
        )
    }
}

/// An operation, fence and affected runtime generation obtained from the witness.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Authority<'a> {
    pub operation: &'a str,
    pub fence: u64,
    pub generation: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct AuthorityEvent<'a> {
    pub authority: Authority<'a>,
    pub time: TimeWindow,
    pub observation: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct ConsumedPhysicalProof<'a> {
    pub authority: Authority<'a>,
    pub physical_observation: &'a str,
    pub terminal_observation: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct Rollback<'a> {
    pub entered: AuthorityEvent<'a>,
    pub physical_quiescence: AuthorityEvent<'a>,
    pub committed: AuthorityEvent<'a>,
    /// An authoritative commit record that identifies the consumed physical proof.
    pub consumed_proof: Option<ConsumedPhysicalProof<'a>>,
}

pub fn check_rollback(rollback: &Rollback<'_>) -> Evaluation {
    let Rollback {
        entered,
        physical_quiescence,
        committed,
        consumed_proof,
    } = *rollback;
    require(
        entered.authority == physical_quiescence.authority
            && entered.authority == committed.authority,
        "rollback_authority",
    )?;
    entered.time.before(
        physical_quiescence.time,
        false,
        "fencing_before_physical_proof",
    )?;
    let linked = consumed_proof.is_some_and(|proof| {
        proof.authority == committed.authority
            && proof.physical_observation == physical_quiescence.observation
            && proof.terminal_observation == committed.observation
    });
    physical_quiescence
        .time
        .before(committed.time, linked, "physical_before_rollback_commit")
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod import_fixture;
#[cfg(test)]
mod import_retirement_tests;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod tests;
