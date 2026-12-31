use super::*;
use crate::store::{
    agent_log::scan_complete_log_with_session,
    agent_log_integrity::{scan_complete_log_with_snapshot_policy, IntegrityFailurePolicy},
    agent_log_telemetry::ScanCaller,
};
use cma_core_store::agent_admission_replay_source::{self, ReplaySourcePlan, ReplaySourcePort};
use layer2_core::{
    ids::AgentId,
    sandbox::{Agent, AgentLogEntry},
};

struct LegacySource<'a>(&'a MongoSandboxStore);

impl ReplaySourcePort for LegacySource<'_> {
    // formal: core — Apply the retained typed scan plan using the original scanner and failure policy. | Existing integrity scanner | Project the plan into the transaction or snapshot scanner with the exact telemetry caller and quarantine/report-only policy. | cma_core_store::agent_admission_replay_source::rules::replay_source_plan
    async fn scan_source(
        &self,
        plan: ReplaySourcePlan,
        agent: &AgentId,
        through: u64,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    ) -> Result<(), TransactionLogError> {
        match plan {
            ReplaySourcePlan::Transaction => {
                scan_complete_log_with_session(
                    ScanCaller::CommandAdmission,
                    self.0,
                    agent,
                    through,
                    session,
                    visit,
                )
                .await
            }
            ReplaySourcePlan::SnapshotQuarantine => {
                scan_complete_log_with_snapshot_policy(
                    ScanCaller::CommandAdmission,
                    self.0,
                    agent,
                    through,
                    session,
                    IntegrityFailurePolicy::Quarantine,
                    visit,
                )
                .await
            }
            ReplaySourcePlan::SnapshotReportOnly => {
                // An uncertain reuse commit can prove the original source only
                // through read-only evidence with no quarantine or repair.
                scan_complete_log_with_snapshot_policy(
                    ScanCaller::UnknownCommitProof,
                    self.0,
                    agent,
                    through,
                    session,
                    IntegrityFailurePolicy::ReportOnly,
                    visit,
                )
                .await
            }
        }
        .map(|_| ())
    }
}

// formal: no decision — Forward the original Agent and session to the moved reader and preserve its error labels.
pub(super) async fn legacy_initial(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
    read: ReplayRead,
) -> Result<Option<AgentLogEntry>, LoadError> {
    agent_admission_replay_source::legacy_initial(&LegacySource(store), agent, session, read)
        .await
        .map_err(LoadError::from)
}
