//! Bind the bounded Ops snapshot to the original Agent Manager domain and transaction ports.

use cma_ops::ledger_collection_command::{self, LedgerCollectionBackend};
pub(crate) use cma_ops::ledger_collection_reads::CollectionReadRefusal;
use cma_ops::ledger_collection_reads::Result;
use cma_ops::ledger_collection_snapshot::{self, LedgerSnapshot, LedgerSnapshotBackend};
use cma_ops::ledger_collection_snapshot_rules::LedgerRuntimeObservation;
use cma_service_auth::mongodb_authority::MongoAuthorityMode;
use layer2_core::sandbox::{Agent, Sandbox, SandboxHierarchyRecord, Workspace, Worktree};
use layer3_adapter::runtime_ledger_collection::{CollectionObservation, CollectionRequest};
use mongodb::{bson::Document, options::ClientOptions, Client, ClientSession, Database};

use crate::store::transaction_terminal::GuardedTerminal as _;
use CollectionReadRefusal::{AuthorityUnavailable, UnknownEligibility};

struct CollectionBackend;

#[async_trait::async_trait]
impl LedgerCollectionBackend for CollectionBackend {
    // formal: no decision — Bind the original application transaction barrier.
    fn bind_client(&self, options: &mut ClientOptions, database: &str) {
        super::transaction_barrier::bind(options, database);
    }

    // formal: no decision — Forward the original database and authority mode to the schema verifier.
    async fn verify_scope(
        &self,
        database: &Database,
        authority: MongoAuthorityMode,
    ) -> ledger_collection_command::Result<()> {
        super::isolation::verify_with_authority(database, authority)
            .await
            .map_err(|_| "bounded ledger collection command refused")
    }

    // formal: no decision — Pass the original request to Ops and retain the existing CLI refusal.
    async fn observe(
        &self,
        client: &Client,
        database: &Database,
        request: &CollectionRequest,
    ) -> ledger_collection_command::Result<CollectionObservation> {
        observe(client, database, request)
            .await
            .map_err(|_| "bounded ledger collection command refused")
    }
}

#[async_trait::async_trait]
impl LedgerSnapshotBackend for CollectionBackend {
    type Sandbox = Sandbox;
    type Workspace = Workspace;
    type Worktree = Worktree;
    type Agent = Agent;

    const AGENT_QUARANTINE_FIELD: &'static str = super::agent_log_integrity::QUARANTINE_FIELD;

    // formal: no decision — Use the existing application transaction start.
    async fn start_snapshot(&self, session: &mut ClientSession) -> Result<()> {
        super::sandbox_mongo::start_transaction(session)
            .await
            .map_err(|_| AuthorityUnavailable)
    }

    // formal: no decision — Return the original guarded abort result to the Ops receipt rule.
    async fn abort_snapshot(&self, session: &mut ClientSession) -> Result<()> {
        session
            .abort_guarded()
            .await
            .map_err(|_| AuthorityUnavailable)
    }

    // formal: no decision — Decode the exact row with the original Sandbox codec.
    fn sandbox(&self, document: &Document) -> Result<Self::Sandbox> {
        super::sandboxes::read_sandbox(document).map_err(|_| UnknownEligibility)
    }

    // formal: no decision — Decode the exact row with the original Workspace codec.
    fn workspace(&self, document: &Document) -> Result<Self::Workspace> {
        super::workspaces::read_workspace(document).map_err(|_| UnknownEligibility)
    }

    // formal: no decision — Decode the exact row with the original Worktree codec.
    fn worktree(&self, document: &Document) -> Result<Self::Worktree> {
        super::worktrees::read_worktree(document).map_err(|_| UnknownEligibility)
    }

    // formal: no decision — Decode the exact row with the original Agent codec.
    fn agent(&self, document: &Document) -> Result<Self::Agent> {
        super::agents::read_agent(document).map_err(|_| UnknownEligibility)
    }

    // formal: no decision — Observe the original Sandbox fields and retained runtime binding.
    fn runtime<'a>(&self, sandbox: &'a Self::Sandbox) -> LedgerRuntimeObservation<'a> {
        let retained = sandbox.retained_runtime_binding();
        LedgerRuntimeObservation {
            sandbox: sandbox.id.as_str(),
            revision: sandbox.revision,
            boot: retained.and_then(|runtime| runtime.boot_id.as_deref()),
            generation: retained.and_then(|runtime| runtime.provision_generation),
        }
    }

    // formal: no decision — Call the original Home attachment identity accessor after Ops admits its read.
    fn home_identity(&self, sandbox: &Self::Sandbox) -> Option<String> {
        sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok())
    }

    // formal: no decision — Observe the exact Workspace ID from the decoder.
    fn workspace_id<'a>(&self, workspace: &'a Self::Workspace) -> &'a str {
        workspace.id.as_str()
    }

    // formal: no decision — Observe the exact Workspace name from the decoder.
    fn workspace_name<'a>(&self, workspace: &'a Self::Workspace) -> &'a str {
        &workspace.name
    }

    // formal: no decision — Observe the exact Worktree ID from the decoder.
    fn worktree_id<'a>(&self, worktree: &'a Self::Worktree) -> &'a str {
        worktree.id.as_str()
    }

    // formal: no decision — Observe the Worktree's original Workspace ID.
    fn worktree_workspace_id<'a>(&self, worktree: &'a Self::Worktree) -> &'a str {
        worktree.workspace_id.as_str()
    }

    // formal: no decision — Observe the exact Worktree name from the decoder.
    fn worktree_name<'a>(&self, worktree: &'a Self::Worktree) -> &'a str {
        &worktree.name
    }

    // formal: no decision — Observe the exact Agent ID from the decoder.
    fn agent_id<'a>(&self, agent: &'a Self::Agent) -> &'a str {
        agent.id.as_str()
    }

    // formal: no decision — Observe the Agent's original Worktree ID.
    fn agent_worktree_id<'a>(&self, agent: &'a Self::Agent) -> &'a str {
        agent.worktree_id.as_str()
    }

    // formal: no decision — Keep the decoded records, credential fields and exact budget in the original wire projection.
    fn project(
        &self,
        request: &CollectionRequest,
        snapshot: LedgerSnapshot<Sandbox, Workspace, Worktree, Agent>,
    ) -> Result<CollectionObservation> {
        SandboxHierarchyRecord {
            credential_renewal_requires_approval: false,
            credential_renewal_agent_id: None,
            sandbox: snapshot.sandbox,
            workspaces: snapshot.workspaces,
            worktrees: snapshot.worktrees,
            agents: snapshot.agents,
        }
        .ledger_collection_observation(
            request,
            layer2_core::now_rfc3339(),
            snapshot.digest,
            snapshot.dependencies,
            snapshot.source_bytes,
        )
        .map_err(|_| UnknownEligibility)
    }
}

// formal: no decision — Bind the Ops CLI to the application's transaction and schema ports.
pub(crate) async fn command(
    request: &std::path::Path,
    destination: &std::path::Path,
) -> ledger_collection_command::Result<()> {
    ledger_collection_command::command(&CollectionBackend, request, destination).await
}

// formal: no decision — Forward the original request and MongoDB handles into the Ops snapshot.
pub(crate) async fn observe(
    client: &Client,
    database: &Database,
    request: &CollectionRequest,
) -> Result<CollectionObservation> {
    ledger_collection_snapshot::observe(&CollectionBackend, client, database, request).await
}
