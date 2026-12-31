//! Keep the retry labels beside the audit age that the core store owns.
pub(super) mod telemetry;

pub(in crate::store) use cma_core_store::agent_worker_transaction::retry_audit::RetryAudits;

/// Age one audit to its exact limit.
#[cfg(test)]
pub(in crate::store) fn expire(audits: &RetryAudits, agent: &layer2_core::sandbox::Agent) {
    let interval = std::time::Duration::from_secs(60 * 60);
    audits.record(agent, std::time::Instant::now() - interval);
}
