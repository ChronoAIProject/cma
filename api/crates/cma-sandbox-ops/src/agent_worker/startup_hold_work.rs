//! Advisory startup hold refresh and admission on the original Store observations.
use std::{
    future::Future,
    time::{Duration, SystemTime},
};

use layer2_core::{
    sandbox::{
        store::{SandboxStoreError, StartupWorkFilter},
        Agent, Sandbox,
    },
    AgentId, SandboxId,
};
use tokio::time::Instant;

use super::{
    startup_hold_work_rules::startup_hold_before_rollback,
    startup_holds::{Admission, Binding, Discovery, StartupHolds},
};

const BINDING_CHECK_TIMEOUT: Duration = Duration::from_millis(150);

// formal: blocked — Refresh the cache-selected Sandbox bindings before choosing this discovery page. | Tokio timeout and Store futures | StartupHolds::refresh_candidates and StartupHolds::discovery | startup_hold_sweep::refresh_observes_original_parent_before_returning_discovery
pub async fn startup_hold_discovery<Read, Observed>(
    holds: Option<&StartupHolds>,
    limit: u16,
    read_sandbox: Read,
) -> Option<Discovery>
where
    Read: Fn(SandboxId) -> Observed,
    Observed: Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
{
    let holds = holds.filter(|holds| holds.pending())?;
    // These bounded, read-only checks also reopen discovery on a changed
    // binding when every sibling is currently excluded from the normal page.
    futures_util::future::join_all(holds.refresh_candidates(Instant::now()).into_iter().map(
        |check| async {
            let current = tokio::time::timeout(BINDING_CHECK_TIMEOUT, async {
                read_sandbox(check.id.clone()).await
            })
            .await;
            let binding = match current {
                Ok(Ok(sandbox)) => sandbox.as_ref().and_then(Binding::current),
                Ok(Err(_)) | Err(_) => {
                    tracing::debug!(
                        "Agent startup hold binding proof unavailable during discovery"
                    );
                    None
                }
            };
            holds.refreshed(check, binding, Instant::now());
        },
    ))
    .await;
    Some(holds.discovery(Instant::now(), limit))
}

// formal: blocked — Read the current Agent and its held Sandbox under one advisory deadline. | Tokio timeout and Store futures | startup_hold_before_rollback and StartupHolds::admit_startup | startup_hold_sweep::startup_hold_admission_checks_the_original_deadline_and_parent
pub async fn startup_hold_admission<'a, ReadAgent, ReadSandbox, Observed>(
    holds: Option<&'a StartupHolds>,
    id: &AgentId,
    now: SystemTime,
    read_agent: ReadAgent,
    read_sandbox: ReadSandbox,
) -> Admission<'a>
where
    ReadAgent: Future<Output = Result<Option<Agent>, SandboxStoreError>>,
    ReadSandbox: FnOnce(SandboxId) -> Observed,
    Observed: Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
{
    let Some(holds) = holds.filter(|holds| holds.pending()) else {
        return Admission::Proceed;
    };
    // These reads only establish the advisory hold. Share one deadline
    // and leave authority and claim validation to the ordinary path.
    let deadline = Instant::now() + BINDING_CHECK_TIMEOUT;
    let agent = match tokio::time::timeout_at(deadline, read_agent).await {
        Ok(Ok(Some(agent))) => agent,
        Ok(Ok(None)) => return Admission::Proceed,
        Ok(Err(_)) | Err(_) => {
            tracing::debug!("Agent startup hold could not validate the current work step");
            return Admission::Proceed;
        }
    };
    let now_ms = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok());
    // The durable deadline makes this attempt eligible for rollback.
    if !startup_hold_before_rollback(
        StartupWorkFilter::can_hold(&agent),
        now_ms,
        agent.operation_lease().map(|lease| lease.deadline_at_ms),
    ) {
        return Admission::Proceed;
    }
    if !holds.holds(&agent.sandbox_id) {
        return Admission::Proceed;
    }
    let binding = match tokio::time::timeout_at(deadline, async {
        read_sandbox(agent.sandbox_id.clone()).await
    })
    .await
    {
        Ok(Ok(sandbox)) => sandbox.as_ref().and_then(Binding::current),
        Ok(Err(_)) | Err(_) => {
            tracing::debug!("Agent startup hold could not validate the current runtime binding");
            return Admission::Proceed;
        }
    };
    let decision = holds.admit_startup(&agent.sandbox_id, id, binding, None, Instant::now(), true);
    match &decision {
        Admission::Hold => {
            metrics::counter!("cma_agent_runtime_startup_hold_suppressed_total").increment(1)
        }
        Admission::Probe(_) => {
            metrics::counter!("cma_agent_runtime_startup_hold_probes_total").increment(1)
        }
        Admission::Proceed => {}
    }
    decision
}
