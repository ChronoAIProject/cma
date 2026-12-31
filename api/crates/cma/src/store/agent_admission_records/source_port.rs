//! Scan the ordinary log for an admission replay with the original scanner and policy.
use crate::store::{
    agent_log::scan_complete_log_with_session,
    agent_log_integrity::{
        scan_complete_log_with_snapshot_policy, IntegrityFailurePolicy, TransactionLogError,
    },
    agent_log_telemetry::ScanCaller,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_admission_replay_source::{ReplaySourcePlan, ReplaySourcePort};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry},
};
use mongodb::ClientSession;

impl ReplaySourcePort for MongoSandboxStore {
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
                    self,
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
                    self,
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
                    self,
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
