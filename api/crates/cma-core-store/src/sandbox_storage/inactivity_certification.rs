//! Transaction-local evidence for legacy histories above the normal scan cap.

use std::{collections::BTreeMap, future::Future, time::Duration};

use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{Agent, InactivityPauseRefusal, SandboxAgentLogActivity},
    AgentId,
};
use mongodb::ClientSession;
use tokio::sync::Semaphore;

use crate::agent_log_storage::inactivity::Preparation;

use super::{
    inactivity_activity::CapturedActivities,
    inactivity_log_budget::{rules::legacy_log_source, MAX_LEGACY_BYTES},
};

pub mod rules;
use rules::{
    certification_action, certification_completion, certification_progress,
    next_certification_agent, preparation_label, CertificationAction, Completion,
    PreparationOutcome, Progress, QuietAgent,
};

pub type CertifiedHeads = BTreeMap<AgentId, SandboxAgentLogActivity>;

/// Reads the proof of one Agent on the caller's session. The future is boxed, so it can move between worker threads.
pub type CurrentProof<C, E> =
    for<'a> fn(
        &'a C,
        &'a Agent,
        &'a mut usize,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<rules::Evidence<SandboxAgentLogActivity>, E>>;

pub struct Unproven {
    pub reason: InactivityPauseRefusal,
    pub next_agent: Option<Box<Agent>>,
}

// formal: core — Read the original proof for each live legacy Agent within the shared allowance and certify only when all of them are proved. | MongoDB session and supplied proof reader | Each Agent adds one entry to the list that the rule judges. A refused allowance ends at once. Also decided by sandbox_storage::inactivity_certification::rules::certification_action, sandbox_storage::inactivity_certification::rules::certification_completion. | sandbox_storage::inactivity_certification::rules::certification_progress
pub async fn capture<C, E>(
    context: &C,
    agents: &[Agent],
    segmented: Option<&CapturedActivities>,
    budget_reason: InactivityPauseRefusal,
    session: &mut ClientSession,
    current: CurrentProof<C, E>,
) -> Result<Result<CertifiedHeads, Unproven>, E> {
    // Reserve from a single Sandbox allowance before reading any raw tail.
    // Only the content-free activity projection survives each check.
    let mut bytes_left = MAX_LEGACY_BYTES as usize;
    let mut heads = BTreeMap::new();
    let mut shown = Vec::with_capacity(agents.len());
    let mut next_agent = None;
    for agent in agents {
        let captured = segmented.is_some_and(|sources| sources.contains(agent));
        if !legacy_log_source(agent.status.is_live(), captured) {
            shown.push(Progress::Complete);
            continue;
        }
        let proof = current(context, agent, &mut bytes_left, session).await?;
        match certification_action(proof, Progress::Complete) {
            CertificationAction::Head(entry) => {
                heads.insert(agent.id.clone(), entry);
                shown.push(Progress::Complete);
            }
            CertificationAction::Defer(open) => {
                shown.push(open);
                if next_certification_agent(
                    next_agent.as_deref(),
                    QuietAgent {
                        status: agent.status.as_str(),
                        work_settled: agent.work.is_settled(),
                        worker_lease: agent.work.lease.is_some(),
                        stop_requested: agent.requested_stop_reason.is_some(),
                        active_turn: agent.conversation.active_turn.is_some(),
                        queued_messages: agent.conversation.queued_messages.len(),
                        head: agent.conversation.last_seq,
                    },
                ) {
                    next_agent = Some(Box::new(agent.clone()));
                }
            }
            CertificationAction::ByteLimit => {
                return Ok(Err(Unproven {
                    reason: InactivityPauseRefusal::LegacyLogProofByteLimit,
                    next_agent: None,
                }));
            }
            CertificationAction::AggregateBytes => {
                return Ok(Err(Unproven {
                    reason: InactivityPauseRefusal::LegacyLogProofAggregateBytes,
                    next_agent: None,
                }));
            }
        }
    }
    match certification_completion(certification_progress(&shown), budget_reason) {
        Completion::Certified => Ok(Ok(heads)),
        Completion::Pending => Ok(Err(Unproven {
            reason: InactivityPauseRefusal::LegacyLogProofPending,
            next_agent,
        })),
        Completion::Missing(reason) => Ok(Err(Unproven { reason, next_agent })),
    }
}

// formal: core — Reserve the original single permit, run one bounded preparation and emit its exact outcome. | sandbox_storage::inactivity_certification::rules::preparation_label
pub async fn prepare_next<E>(
    permits: &Semaphore,
    advance: impl Future<Output = Result<Preparation, E>>,
) {
    let Ok(_permit) = permits.try_acquire() else {
        return;
    };
    let observed = match tokio::time::timeout(Duration::from_secs(5), advance).await {
        Ok(Ok(Preparation::Pending)) => PreparationOutcome::Progress,
        Ok(Ok(Preparation::Certified)) => PreparationOutcome::Certified,
        Ok(Ok(Preparation::ByteLimit)) => PreparationOutcome::ByteLimit,
        Ok(Err(_)) => PreparationOutcome::Refused,
        Err(_) => PreparationOutcome::Timeout,
    };
    metrics::counter!("cma_auto_pause_log_preparation_total", "outcome" => preparation_label(observed))
        .increment(1);
}
