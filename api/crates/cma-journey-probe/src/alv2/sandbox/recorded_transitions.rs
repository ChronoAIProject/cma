//! Revive and image-update observations reconstructed from a closed bundle.

use super::{
    require,
    timeline::{
        count_value, home, id_value, point, retained, single, state, state_value, Timeline,
    },
    validate_recorded, Case, ChildOutcome, Finding, Observation, Operation, Revive, ReviveStage,
    ReviveTimeout, Update, UpdateFallback, UpdateStage,
};
use crate::alv2::types::{
    Domain, FactValue, FaultKind, Manifest, OperationResult, Source, Stage, SubjectRole,
};
use std::{collections::BTreeMap, path::Path};

const RUNNER: &[Source] = &[Source::Runner];
const MONGO: &[Source] = &[Source::MongoMajority];
const K8S: &[Source] = &[Source::K8sOperator];

/// Verify a Revive or image-update case from source-scoped records, witnessed
/// events and the operator's fault receipts.
pub fn validate_imported_transition(
    case: &Case,
    manifest: &Manifest,
    result: &OperationResult,
    bundle_root: &Path,
) -> Vec<Finding> {
    let timeline = Timeline::new(manifest, result, bundle_root);
    let compound_cap_resolved = manifest
        .policy
        .deadline_interpretation_ref
        .as_ref()
        .is_some_and(|artifact| timeline.records.witness(artifact).is_ok());
    let outcome = match (case.operation, case.variant) {
        (
            Operation::ManualRevive | Operation::MessageRevive,
            "revive_pending_timeout" | "revive_message_timeout",
        ) => revive_timeout(&timeline, manifest, case).map(|observation| {
            validate_recorded(
                case,
                result,
                Observation::ReviveTimeout(&observation),
                compound_cap_resolved,
            )
        }),
        (Operation::ManualRevive | Operation::MessageRevive, _) => {
            revive(&timeline, case).map(|(observation, invalid)| {
                validate_recorded(
                    case,
                    result,
                    Observation::Revive {
                        transition: &observation,
                        invalid_child: invalid,
                    },
                    compound_cap_resolved,
                )
            })
        }
        (Operation::PausedUpdate, "update_paused_first_timeout") => paused_update_first_timeout(
            &timeline, manifest, case,
        )
        .map(|(observation, cleared, attempts)| {
            validate_recorded(
                case,
                result,
                Observation::PausedUpdateFirstTimeout {
                    revive: &observation,
                    followup_intent_cleared: cleared,
                    target_attempts: attempts,
                },
                compound_cap_resolved,
            )
        }),
        (Operation::ActiveUpdate | Operation::PausedUpdate, _) => update(&timeline, manifest, case)
            .map(|observation| {
                validate_recorded(
                    case,
                    result,
                    Observation::Update(&observation),
                    compound_cap_resolved,
                )
            }),
        _ => Err(Finding::Failed("transition_case_identity")),
    };
    outcome.unwrap_or_else(|finding| vec![finding])
}

fn revive<'a>(t: &Timeline<'a, '_>, case: &Case) -> Result<(Revive<'a>, Option<&'a str>), Finding> {
    let r = &t.records;
    let sandbox = t.primary()?;
    let m_before = t.record(sandbox, Domain::M, Stage::Before)?;
    let m_settled = t.record(sandbox, Domain::M, Stage::Settled)?;
    require(
        r.id(m_before, "sandbox_state")? == "paused",
        "revive_paused_predecessor",
    )?;
    let original_image = r.id(m_before, "image_sha256")?;
    require(
        r.id(m_settled, "image_sha256")? == original_image,
        "revive_recorded_image",
    )?;
    let k_before = t.record(sandbox, Domain::K, Stage::Before)?;
    let k_settled = t.record(sandbox, Domain::K, Stage::Settled)?;
    let launched_image = r.id(k_settled, "image_sha256")?;
    let original_pvc = r.id(k_before, "pvc_ref")?;
    let settled_home = home(r, k_settled)?;
    let before_data = retained(r, t.record(sandbox, Domain::R, Stage::Before)?)?;
    let after_data = retained(r, t.record(sandbox, Domain::R, Stage::Settled)?)?;
    let released_default = t.sample_id("active_default_image_sha256", MONGO)?;

    let agents = r.ids(m_before, "agent_ids")?;
    let mut original_sessions = BTreeMap::new();
    let mut child_outcomes = BTreeMap::new();
    for child in t.subjects(SubjectRole::Child) {
        let agent = child.resource_ref.as_str();
        require(
            child.owner_ref == sandbox.owner_ref
                && agents.contains(agent)
                && !original_sessions.contains_key(agent),
            "revive_child_identity",
        )?;
        let session = single(
            r.ids(t.record(child, Domain::R, Stage::Before)?, "session_ids")?,
            "revive_child_original_session",
        )?;
        let outcome = match r.id(t.record(child, Domain::M, Stage::Settled)?, "agent_state")? {
            "ready" => ChildOutcome::Ready {
                session: single(
                    r.ids(t.record(child, Domain::R, Stage::Settled)?, "session_ids")?,
                    "revive_child_reopened_session",
                )?,
            },
            "failed" => ChildOutcome::Failed,
            _ => return Err(Finding::Failed("revive_child_terminal_state")),
        };
        original_sessions.insert(agent, session);
        child_outcomes.insert(agent, outcome);
    }
    require(
        original_sessions.len() == agents.len(),
        "revive_exact_child_scope",
    )?;
    let invalid_child = if case.variant == "revive_one_session_invalid" {
        Some(
            t.fault_child(
                FaultKind::SavedSessionInvalid,
                "revive_invalid_child_identity",
            )?
            .resource_ref
            .as_str(),
        )
    } else {
        None
    };
    let dispatch = t.event("dispatch", RUNNER)?;
    let terminal = t.event("terminal", RUNNER)?;
    let e2e = t.measured("e2e", dispatch, terminal)?;
    let observation = Revive {
        original_image,
        released_default,
        launched_image,
        original_pvc,
        settled_home,
        before_data,
        after_data,
        original_sessions,
        child_outcomes,
        state: state(r.id(m_settled, "sandbox_state")?, "revive_sandbox_state")?,
        e2e,
    };

    let failed: Vec<_> = observation
        .child_outcomes
        .iter()
        .filter(|(_, outcome)| **outcome == ChildOutcome::Failed)
        .map(|(child, _)| *child)
        .collect();
    for (key, expected) in [
        ("original_image_sha256", id_value(original_image)?),
        ("launched_image_sha256", id_value(launched_image)?),
        ("original_pvc_ref", id_value(original_pvc)?),
        ("final_pvc_ref", id_value(observation.settled_home.pvc)?),
        (
            "healthy_child_count",
            count_value((observation.child_outcomes.len() - failed.len()) as u64)?,
        ),
        ("failed_child_count", count_value(failed.len() as u64)?),
        ("sandbox_state_after", state_value(observation.state)?),
    ] {
        t.summary(key, expected)?;
    }
    if let Some(child) = invalid_child {
        t.summary("invalid_child_ref", id_value(child)?)?;
        t.summary(
            "only_invalid_child_failed",
            FactValue::Bool(failed == [child]),
        )?;
    }
    Ok((observation, invalid_child))
}

fn revive_timeout<'a>(
    t: &Timeline<'a, '_>,
    manifest: &Manifest,
    case: &Case,
) -> Result<ReviveTimeout<'a>, Finding> {
    let r = &t.records;
    let sandbox = t.primary()?;
    let m_before = t.record(sandbox, Domain::M, Stage::Before)?;
    let m_settled = t.record(sandbox, Domain::M, Stage::Settled)?;
    let m_followup = t.record(sandbox, Domain::M, Stage::Followup)?;
    require(
        r.id(m_before, "sandbox_state")? == "paused",
        "revive_paused_predecessor",
    )?;
    let k_before = t.record(sandbox, Domain::K, Stage::Before)?;
    let k_settled = t.record(sandbox, Domain::K, Stage::Settled)?;
    let original_claims = r.ids(k_before, "claim_ids")?;
    let partial_claims = r
        .ids(k_settled, "claim_ids")?
        .into_iter()
        .filter(|claim| !original_claims.contains(claim))
        .collect();

    let admitted = t.event("durable_admitted", MONGO)?;
    let deadline = t.event("deadline", MONGO)?;
    let entered = t.event("rollback_entered", MONGO)?;
    let dispatch = t.event("dispatch", RUNNER)?;
    let terminal = t.event("terminal", RUNNER)?;

    let (queued_command, failed_command) = if case.variant == "revive_message_timeout" {
        let queued = single(r.ids(m_before, "unfinished_command_ids")?, "parked_command")?;
        let command = t
            .subjects(SubjectRole::AffectedOperation)
            .find(|subject| subject.resource_ref.as_str() == queued)
            .ok_or(Finding::Blocked("parked_command_settlement"))?;
        let settled = t.record(command, Domain::M, Stage::Settled)?;
        require(
            r.ids(m_settled, "unfinished_command_ids")?.is_empty(),
            "parked_command_explicit_failure",
        )?;
        let failed = (r.id(settled, "command_state")? == "failed").then_some(queued);
        (Some(queued), failed)
    } else {
        (None, None)
    };

    let observation = ReviveTimeout {
        original_deadline: t.exact(admitted, deadline, "revive_original_deadline")?,
        entered_since_admission: t.elapsed(admitted, entered, "revive_timeout_boundaries")?,
        rollback: t.rollback(manifest, sandbox)?,
        original_pvc: r.id(k_before, "pvc_ref")?,
        settled_home: home(r, k_settled)?,
        before_data: retained(r, t.record(sandbox, Domain::R, Stage::Before)?)?,
        after_data: retained(r, t.record(sandbox, Domain::R, Stage::Settled)?)?,
        state: state(r.id(m_settled, "sandbox_state")?, "revive_sandbox_state")?,
        partial_pods: r.ids(k_settled, "pod_ids")?,
        partial_claims,
        retry_admissible: r.id(m_followup, "sandbox_state")? == "paused"
            && r.ids(m_followup, "active_lease_ids")?.is_empty(),
        queued_command,
        failed_command,
        full_e2e: t.measured("e2e", dispatch, terminal)?,
    };
    for (key, expected) in [
        ("original_pvc_ref", id_value(observation.original_pvc)?),
        ("final_pvc_ref", id_value(observation.settled_home.pvc)?),
        ("sandbox_state_after", state_value(observation.state)?),
        (
            "partial_pod_count",
            count_value(observation.partial_pods.len() as u64)?,
        ),
        (
            "partial_claim_count",
            count_value(observation.partial_claims.len() as u64)?,
        ),
        (
            "retry_admissible",
            FactValue::Bool(observation.retry_admissible),
        ),
    ] {
        t.summary(key, expected)?;
    }
    if case.variant == "revive_message_timeout" {
        t.summary(
            "queued_command_settled",
            FactValue::Bool(failed_command.is_some() && failed_command == queued_command),
        )?;
    }
    Ok(observation)
}

fn paused_update_first_timeout<'a>(
    t: &Timeline<'a, '_>,
    manifest: &Manifest,
    case: &Case,
) -> Result<(ReviveTimeout<'a>, bool, u64), Finding> {
    let observation = revive_timeout(t, manifest, case)?;
    let cleared = t.sample_flag("followup_intent_cleared", MONGO)?;
    let stages = t.sample_count("distinct_stage_op_count", MONGO)?;
    require(stages >= 1, "update_first_timeout_clears_followup")?;
    let target_attempts = stages - 1;
    t.summary(
        "target_not_started_after_first_timeout",
        FactValue::Bool(target_attempts == 0),
    )?;
    Ok((observation, cleared, target_attempts))
}

fn update<'a>(
    t: &Timeline<'a, '_>,
    manifest: &Manifest,
    case: &Case,
) -> Result<Update<'a>, Finding> {
    let r = &t.records;
    let paused = case.operation == Operation::PausedUpdate;
    let sandbox = t.primary()?;
    let update_operation = sandbox
        .operation_ref
        .as_ref()
        .ok_or(Finding::Blocked("update_stage_operation"))?
        .as_str();
    let m_before = t.record(sandbox, Domain::M, Stage::Before)?;
    let m_settled = t.record(sandbox, Domain::M, Stage::Settled)?;
    require(
        r.id(m_before, "sandbox_state")? == if paused { "paused" } else { "active" },
        "update_predecessor_state",
    )?;
    let original_image = r.id(m_before, "image_sha256")?;
    let final_image = r.id(m_settled, "image_sha256")?;
    let final_state = state(r.id(m_settled, "sandbox_state")?, "update_terminal_state")?;
    let k_before = t.record(sandbox, Domain::K, Stage::Before)?;
    let k_settled = t.record(sandbox, Domain::K, Stage::Settled)?;
    if final_state == super::SandboxState::Active {
        require(
            r.id(k_settled, "image_sha256")? == final_image,
            "update_running_image",
        )?;
    }
    let r_before = t.record(sandbox, Domain::R, Stage::Before)?;
    let r_settled = t.record(sandbox, Domain::R, Stage::Settled)?;
    let target = t.sample_id("target_image_sha256", MONGO)?;
    let rollback_image = t.sample_id("rollback_image_sha256", MONGO)?;

    let dispatch = t.event("dispatch", RUNNER)?;
    let terminal = t.event("terminal", RUNNER)?;
    let target_admitted = t.event("target_admitted", MONGO)?;
    let full_e2e = t.measured("e2e", dispatch, terminal)?;
    // Source order is verified pairwise below; ordinal windows carry that order.
    let admitted_at = point(1)?;

    let (revive_stage, update_leg, followup_intent_cleared) = if paused {
        let stage = t.single_subject(SubjectRole::AffectedOperation, "update_revive_stage")?;
        let stage_terminal = t.record(stage, Domain::M, Stage::Terminal)?;
        let original_active = t.event("original_active", MONGO)?;
        let stage_observation = ReviveStage {
            operation: stage
                .operation_ref
                .as_ref()
                .ok_or(Finding::Blocked("update_revive_stage"))?
                .as_str(),
            image: r.id(stage_terminal, "image_sha256")?,
            active_at: point(0)?,
            elapsed: t.measured("revive_leg", dispatch, original_active)?,
        };
        t.ordered(original_active, target_admitted, "revive_before_update")?;
        (
            Some(stage_observation),
            t.measured("update_leg", target_admitted, terminal)?,
            t.sample_flag("followup_intent_cleared", MONGO)?,
        )
    } else {
        (None, full_e2e, false)
    };

    let fallback = match case.variant {
        "update_bad_start"
        | "update_bad_handshake"
        | "update_paused_bad_target"
        | "update_old_image_timeout" => {
            let absent = t.event("bad_target_absent", K8S)?;
            let launch = t.event("rollback_launch", K8S)?;
            let leg_end = if case.variant == "update_old_image_timeout" {
                t.event("rollback_entered", MONGO)?
            } else {
                t.event(
                    "rollback_image_ready",
                    &[Source::Runtime, Source::MongoMajority],
                )?
            };
            t.ordered(absent, launch, "bad_target_absent_before_original_launch")?;
            Some(UpdateFallback {
                rejected_target_absent_at: point(0)?,
                original_launch_at: point(1)?,
                original_leg: t.measured("rollback_leg", launch, leg_end)?,
                exact_target_pod_absent: t.sample_count("bad_target_pod_count", K8S)? == 0,
                notice_observed: t.sample_flag(
                    "rollback_notice_observed",
                    &[Source::Runner, Source::MongoMajority],
                )?,
                rollback: if case.variant == "update_old_image_timeout" {
                    Some(t.rollback(manifest, sandbox)?)
                } else {
                    None
                },
            })
        }
        _ => None,
    };

    let observation = Update {
        original_image,
        final_image,
        original_pvc: r.id(k_before, "pvc_ref")?,
        settled_home: home(r, k_settled)?,
        before_data: retained(r, r_before)?,
        after_data: retained(r, r_settled)?,
        state: final_state,
        followup_intent_cleared,
        revive: revive_stage,
        update: UpdateStage {
            operation: update_operation,
            admitted_at,
            rollback_image,
            target,
            elapsed: update_leg,
        },
        fallback,
        full_e2e,
    };
    for (key, expected) in [
        ("original_image_sha256", id_value(original_image)?),
        ("final_image_sha256", id_value(final_image)?),
        (
            "data_sha256_before",
            id_value(observation.before_data.data)?,
        ),
        ("data_sha256_after", id_value(observation.after_data.data)?),
        (
            "history_sha256_before",
            id_value(observation.before_data.history)?,
        ),
        (
            "history_sha256_after",
            id_value(observation.after_data.history)?,
        ),
        ("final_state", state_value(final_state)?),
        (
            "distinct_stage_op_count",
            count_value(if paused { 2 } else { 1 })?,
        ),
    ] {
        t.summary(key, expected)?;
    }
    if let Some(revive) = observation.revive {
        t.summary(
            "first_leg_original_image",
            FactValue::Bool(revive.image == original_image),
        )?;
    }
    Ok(observation)
}
