//! Agent Manager's database authority and hierarchy codecs for retirement observation.
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_ops::ledger_retirement::{self, Evidence, LedgerRetirementBackend, Result, INVALID};
use cma_ops::ledger_retirement_rules::{
    retirement_sandbox, retirement_sandbox_identity, RetirementScope,
};
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, SandboxHierarchyRecord};
use layer3_adapter::runtime_ledger_retirement::RuntimeLedgerRetirementSnapshot;
use mongodb::{bson::Document, options::ClientOptions, Client, ClientSession, Database};
use sha2::Digest;
use std::path::Path;

use super::{
    agents::read_agent, sandboxes::read_sandbox, workspaces::read_workspace,
    worktrees::read_worktree,
};

struct RetirementBackend;

#[async_trait::async_trait]
impl LedgerRetirementBackend for RetirementBackend {
    // formal: no decision — Forward the supplied MongoDB options and database to the application transaction barrier.
    fn bind_client(&self, options: &mut ClientOptions, database: &str) {
        super::transaction_barrier::bind(options, database);
    }

    // formal: blocked — MongoDB verifies the supplied database and authority mode before retirement_sandbox can admit the snapshot. | store::sandbox_mongo_integration_tests::ledger_retirement_tests::snapshot_observes_settled_deletion_without_writes_or_startup_ddl
    async fn verify_scope(&self, database: &Database, authority: MongoAuthorityMode) -> Result<()> {
        super::isolation::verify_with_authority(database, authority)
            .await
            .map_err(|_| INVALID)
    }

    // formal: no decision — Forward the original client, database and Sandbox to the guarded observer.
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        sandbox: &str,
    ) -> Result<RuntimeLedgerRetirementSnapshot> {
        observe(client, database, sandbox).await
    }
}

// formal: no decision — Forward the original Sandbox and destination with the application backend to Ops.
pub(crate) async fn command(sandbox: &str, destination: &Path) -> Result<()> {
    ledger_retirement::command(&RetirementBackend, sandbox, destination).await
}

// formal: blocked — MongoDB starts a snapshot after retirement_sandbox and aborts the read-only snapshot after the read, including on success. | store::sandbox_mongo_integration_tests::ledger_retirement_tests::snapshot_observes_settled_deletion_without_writes_or_startup_ddl
pub(super) async fn observe(
    client: &Client,
    database: &Database,
    sandbox: &str,
) -> Result<RuntimeLedgerRetirementSnapshot> {
    if !retirement_sandbox(sandbox) {
        return Err(INVALID);
    }
    let mut session = client.start_session().await.map_err(|_| INVALID)?;
    super::sandbox_mongo::start_transaction(&mut session)
        .await
        .map_err(|_| INVALID)?;
    let result = read(database, sandbox, &mut session).await;
    let aborted = session.abort_guarded().await.map_err(|_| INVALID);
    aborted?;
    result
}

// formal: blocked — MongoDB, typed hierarchy decoding and the wall clock apply retirement_sandbox_identity and the retirement_child_query layouts in one session. | store::sandbox_mongo_integration_tests::ledger_retirement_tests::snapshot_refuses_projection_drift_corruption_missing_parent_and_future_fields
async fn read(
    database: &Database,
    sandbox: &str,
    session: &mut ClientSession,
) -> Result<RuntimeLedgerRetirementSnapshot> {
    let mut evidence = Evidence::default();
    let document = evidence.sandbox(database, sandbox, session).await?;
    let parent = read_sandbox(&document).map_err(|_| INVALID)?;
    if !retirement_sandbox_identity(parent.id.as_str(), sandbox) {
        return Err(INVALID);
    }
    let workspaces = evidence
        .children(
            database,
            sandbox,
            RetirementScope::Workspaces,
            session,
            read_workspace,
        )
        .await?;
    let workspace_ids: Vec<_> = workspaces
        .iter()
        .map(|value| value.id.to_string())
        .collect();
    let worktrees = evidence
        .children(
            database,
            sandbox,
            RetirementScope::Worktrees(&workspace_ids),
            session,
            read_worktree,
        )
        .await?;
    let worktree_ids: Vec<_> = worktrees.iter().map(|value| value.id.to_string()).collect();
    let agents = evidence
        .children(
            database,
            sandbox,
            RetirementScope::Agents(&worktree_ids),
            session,
            read_retirement_agent,
        )
        .await?;
    let snapshot = SandboxHierarchyRecord {
        credential_renewal_requires_approval: false,
        credential_renewal_agent_id: None,
        sandbox: parent,
        workspaces,
        worktrees,
        agents,
    };
    snapshot
        .ledger_retirement_observation(
            layer2_core::now_rfc3339(),
            format!("{:x}", evidence.into_digest().finalize()),
        )
        .map_err(|_| INVALID)
}

// formal: blocked — BSON exposes the original quarantine marker to retirement_agent before the application decoder. | store::sandbox_mongo_integration_tests::ledger_retirement_tests::snapshot_refuses_quarantined_deletion_without_changing_evidence
fn read_retirement_agent(document: &Document) -> std::result::Result<Agent, SandboxStoreError> {
    if !ledger_retirement::agent_observable(document, super::agent_log_integrity::QUARANTINE_FIELD)
    {
        return Err(SandboxStoreError::Corrupt(
            "Agent log integrity is quarantined".into(),
        ));
    }
    read_agent(document)
}
