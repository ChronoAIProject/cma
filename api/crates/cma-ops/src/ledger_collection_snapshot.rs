//! Read the exact dependency closure for runtime ledger candidates in one snapshot.

use std::{collections::BTreeMap, time::Duration};

use cma_runtime_wire::runtime_ledger_collection::{
    CollectionGroup, CollectionObservation, CollectionRequest,
};
use mongodb::{bson::Document, Client, ClientSession, Database};

use crate::ledger_collection_reads::{
    CollectionReadRefusal::{
        AuthorityUnavailable, InvalidEvidence, StaleAuthority, UnknownEligibility,
    },
    ReadBudget, Result,
};
use crate::ledger_collection_snapshot_rules::{
    ledger_collection_dependency, ledger_collection_home, ledger_collection_parents,
    ledger_collection_read_plan, ledger_collection_release, ledger_collection_runtime,
    ledger_group_first_read, LedgerGroupObservation, LedgerGroupRead, LedgerRuntimeObservation,
    LedgerRuntimeRequest,
};
use crate::ledger_retirement_rules::retirement_agent;

/// The original application domain codecs and guarded transaction coordination.
#[async_trait::async_trait]
pub trait LedgerSnapshotBackend: Sync {
    type Sandbox: Send;
    type Workspace: PartialEq + Send;
    type Worktree: PartialEq + Send;
    type Agent: PartialEq + Send;

    const AGENT_QUARANTINE_FIELD: &'static str;

    async fn start_snapshot(&self, session: &mut ClientSession) -> Result<()>;
    async fn abort_snapshot(&self, session: &mut ClientSession) -> Result<()>;

    fn sandbox(&self, document: &Document) -> Result<Self::Sandbox>;
    fn workspace(&self, document: &Document) -> Result<Self::Workspace>;
    fn worktree(&self, document: &Document) -> Result<Self::Worktree>;
    fn agent(&self, document: &Document) -> Result<Self::Agent>;

    fn runtime<'a>(&self, sandbox: &'a Self::Sandbox) -> LedgerRuntimeObservation<'a>;
    fn home_identity(&self, sandbox: &Self::Sandbox) -> Option<String>;
    fn workspace_id<'a>(&self, workspace: &'a Self::Workspace) -> &'a str;
    fn workspace_name<'a>(&self, workspace: &'a Self::Workspace) -> &'a str;
    fn worktree_id<'a>(&self, worktree: &'a Self::Worktree) -> &'a str;
    fn worktree_workspace_id<'a>(&self, worktree: &'a Self::Worktree) -> &'a str;
    fn worktree_name<'a>(&self, worktree: &'a Self::Worktree) -> &'a str;
    fn agent_id<'a>(&self, agent: &'a Self::Agent) -> &'a str;
    fn agent_worktree_id<'a>(&self, agent: &'a Self::Agent) -> &'a str;

    fn project(
        &self,
        request: &CollectionRequest,
        snapshot: LedgerSnapshot<Self::Sandbox, Self::Workspace, Self::Worktree, Self::Agent>,
    ) -> Result<CollectionObservation>;
}

pub struct LedgerSnapshot<Sandbox, Workspace, Worktree, Agent> {
    pub sandbox: Sandbox,
    pub workspaces: Vec<Workspace>,
    pub worktrees: Vec<Worktree>,
    pub agents: Vec<Agent>,
    pub digest: String,
    pub dependencies: u64,
    pub source_bytes: u64,
}

// formal: blocked — MongoDB and the application transaction ports use ledger_collection_read_plan before opening a session and ledger_collection_release after attempting the abort. | ledger_collection_snapshot_boundary::ledger_requires_admission_and_acknowledged_abort
pub async fn observe(
    backend: &impl LedgerSnapshotBackend,
    client: &Client,
    database: &Database,
    request: &CollectionRequest,
) -> Result<CollectionObservation> {
    let seconds = ledger_collection_read_plan(request.validate()).ok_or(InvalidEvidence)?;
    tokio::time::timeout(Duration::from_secs(seconds), async {
        let mut session = client
            .start_session()
            .await
            .map_err(|_| AuthorityUnavailable)?;
        backend.start_snapshot(&mut session).await?;
        let result = read(backend, database, request, &mut session).await;
        let released = backend.abort_snapshot(&mut session).await.is_ok();
        ledger_collection_release(released, result, AuthorityUnavailable)
    })
    .await
    .map_err(|_| AuthorityUnavailable)?
}

// formal: blocked — MongoDB snapshot reads and application codecs provide the values to ledger_collection_runtime, ledger_collection_home, ledger_group_first_read, ledger_collection_parents and ledger_collection_dependency. | ledger_collection_snapshot_boundary::ledger_runtime_identity_requires_every_binding_field
async fn read(
    backend: &impl LedgerSnapshotBackend,
    database: &Database,
    request: &CollectionRequest,
    session: &mut ClientSession,
) -> Result<CollectionObservation> {
    let mut budget = ReadBudget::new(database, session, request);
    let expected = &request.binding;
    let parent = budget.one("sandboxes", &expected.sandbox_id).await?;
    let sandbox = backend.sandbox(&parent)?;
    if !ledger_collection_runtime(
        backend.runtime(&sandbox),
        LedgerRuntimeRequest {
            sandbox: &expected.sandbox_id,
            revision: expected.sandbox_revision,
            boot: &expected.boot_id,
            generation: expected.generation,
        },
    ) {
        return Err(StaleAuthority);
    }
    let home = backend.home_identity(&sandbox);
    if !ledger_collection_home(home.as_deref(), &expected.home_identity) {
        return Err(StaleAuthority);
    }
    let mut workspaces = BTreeMap::new();
    let mut worktrees = BTreeMap::new();
    let mut agents = BTreeMap::new();
    for group in &request.groups {
        let selection = match group {
            CollectionGroup::Agent { agent_id } => LedgerGroupObservation::Agent(agent_id),
            CollectionGroup::Worktree { workspace, name } => LedgerGroupObservation::Named {
                workspace,
                worktree: name,
            },
        };
        let (workspace, worktree) = match ledger_group_first_read(selection, &expected.sandbox_id) {
            LedgerGroupRead::Agent {
                id,
                agent_collection,
                worktree_collection,
                workspace_collection,
            } => {
                let document = budget.one(agent_collection, id).await?;
                let agent = decode_agent(backend, &document)?;
                let document = budget
                    .one(worktree_collection, backend.agent_worktree_id(&agent))
                    .await?;
                let worktree = backend.worktree(&document)?;
                let document = budget
                    .one(
                        workspace_collection,
                        backend.worktree_workspace_id(&worktree),
                    )
                    .await?;
                let workspace = backend.workspace(&document)?;
                let id = backend.agent_id(&agent).to_owned();
                insert_dependency(&mut agents, id, agent)?;
                (workspace, worktree)
            }
            LedgerGroupRead::Named {
                sandbox,
                workspace,
                worktree,
            } => read_named_worktree(backend, &mut budget, sandbox, workspace, worktree).await?,
        };
        // Resolve both physical names for Agent candidates too.
        let (named_workspace, named_worktree) = read_named_worktree(
            backend,
            &mut budget,
            &expected.sandbox_id,
            backend.workspace_name(&workspace),
            backend.worktree_name(&worktree),
        )
        .await?;
        if !ledger_collection_parents(
            !workspace.ne(&named_workspace),
            !worktree.ne(&named_worktree),
        ) {
            return Err(UnknownEligibility);
        }
        for document in budget
            .agents_for_worktree(backend.worktree_id(&worktree))
            .await?
        {
            let agent = decode_agent(backend, &document)?;
            let id = backend.agent_id(&agent).to_owned();
            insert_dependency(&mut agents, id, agent)?;
        }
        let workspace_id = backend.workspace_id(&workspace).to_owned();
        let worktree_id = backend.worktree_id(&worktree).to_owned();
        insert_dependency(&mut workspaces, workspace_id, workspace)?;
        insert_dependency(&mut worktrees, worktree_id, worktree)?;
    }
    let (digest, dependencies, source_bytes) = budget.finish();
    backend.project(
        request,
        LedgerSnapshot {
            sandbox,
            workspaces: workspaces.into_values().collect(),
            worktrees: worktrees.into_values().collect(),
            agents: agents.into_values().collect(),
            digest,
            dependencies,
            source_bytes,
        },
    )
}

// formal: blocked — MongoDB ReadBudget uses ledger_select_row for the ordered name reads, with the Worktree lookup using the decoded Workspace ID. | ledger_collection_snapshot_boundary::ledger_group_roots_and_parents_are_exact
async fn read_named_worktree<Backend: LedgerSnapshotBackend>(
    backend: &Backend,
    budget: &mut ReadBudget<'_>,
    sandbox: &str,
    workspace_name: &str,
    worktree_name: &str,
) -> Result<(Backend::Workspace, Backend::Worktree)> {
    let document = budget.named_workspace(sandbox, workspace_name).await?;
    let workspace = backend.workspace(&document)?;
    let document = budget
        .named_worktree(backend.workspace_id(&workspace), worktree_name)
        .await?;
    let worktree = backend.worktree(&document)?;
    Ok((workspace, worktree))
}

// formal: core — Pass observed BSON quarantine-key presence to retirement_agent before decoding the original Agent. | ledger_retirement_rules::retirement_agent
fn decode_agent<Backend: LedgerSnapshotBackend>(
    backend: &Backend,
    document: &Document,
) -> Result<Backend::Agent> {
    if !retirement_agent(document.contains_key(Backend::AGENT_QUARANTINE_FIELD)) {
        return Err(UnknownEligibility);
    }
    backend.agent(document)
}

// formal: core — Pass the observed full equality for the occupied map key to ledger_collection_dependency before updating the sorted map. | ledger_collection_snapshot_rules::ledger_collection_dependency
fn insert_dependency<T: PartialEq>(
    map: &mut BTreeMap<String, T>,
    key: String,
    current: T,
) -> Result<()> {
    let prior_same = map.get(&key).map(|prior| !prior.ne(&current));
    let current = ledger_collection_dependency(prior_same, current).ok_or(UnknownEligibility)?;
    map.insert(key, current);
    Ok(())
}
