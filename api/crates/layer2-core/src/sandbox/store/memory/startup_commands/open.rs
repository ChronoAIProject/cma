use super::super::agent_lifecycle::startup::{self, MemoryAgentStartup};
use super::*;
use crate::ids::WorktreeId;
use crate::sandbox::store::{AgentStartupClaim, AgentStartupReady};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload, RuntimeIdentity};
use std::sync::Arc;

#[derive(PartialEq, Eq)]
pub(in crate::sandbox::store) struct StartupOpen {
    pub(in crate::sandbox::store::memory) payload: OpenAgentCompletePayload,
    digest: String,
    operation_id: String,
    runtime_id: String,
    provenance: MutationProvenance,
    worktree_id: WorktreeId,
    worktree_path: String,
    worktree_branch: String,
    resolved_skills: Option<Vec<crate::sandbox::ResolvedAgentSkill>>,
}

fn provenance(claim: &AgentStartupClaim) -> Option<(String, MutationProvenance)> {
    let runtime = claim.sandbox.runtime.as_ref()?;
    let generation = runtime
        .provision_generation
        .filter(|generation| *generation > 0)?;
    let boot_id = runtime
        .boot_id
        .clone()
        .filter(|_| runtime.valid_boot_id())?;
    let home_identity = claim
        .sandbox
        .lifecycle
        .home
        .as_ref()?
        .attachment()?
        .identity()
        .ok()?;
    Some((
        runtime.runtime_id.clone(),
        MutationProvenance {
            originating_fence: claim.lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: claim.sandbox.id.to_string(),
                generation,
                home_identity,
                boot_id,
            },
            workspace_id: Some(claim.workspace.id.to_string()),
        },
    ))
}

// formal: no decision — Borrow the seven Workspace coordinates checked by the offline Open rule.
pub(in crate::sandbox::store::memory) fn observed_workspace(
    workspace: &Workspace,
) -> cma_operation_runner::original_open::OfflineWorkspace<'_> {
    cma_operation_runner::original_open::OfflineWorkspace {
        id: workspace.id.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
        created_at: &workspace.created_at,
        name: &workspace.name,
        path: &workspace.path,
        commit: workspace.resolved_commit.as_deref(),
    }
}

// formal: no decision — Borrow the original checkout and its linked Agent and scope.
pub(in crate::sandbox::store::memory) fn observed_tree(
    tree: &Worktree,
) -> cma_operation_runner::original_open::OfflineTree<'_> {
    cma_operation_runner::original_open::OfflineTree {
        id: tree.id.as_str(),
        agent: tree.agent_id.as_ref().map(AgentId::as_str),
        workspace: tree.workspace_id.as_str(),
        sandbox: tree.sandbox_id.as_str(),
        owner: tree.owner.as_str(),
        name: &tree.name,
        path: &tree.path,
        base: &tree.base_commit,
        status: tree.status,
        branch: &tree.branch,
    }
}

// formal: no decision — Borrow the original admitted lease fields.
pub(in crate::sandbox::store::memory) fn observed_lease(
    lease: &crate::sandbox::lifecycle::ActiveOpLease,
) -> cma_operation_runner::original_open::StartupLease<'_> {
    cma_operation_runner::original_open::StartupLease {
        id: &lease.op_id,
        kind: lease.op_kind,
        fence: lease.op_fence,
        origin: lease.originating_fence(),
        owner: &lease.owner_member,
        phase: lease.phase,
    }
}

// formal: no decision — Borrow the stored Ready proof fields inspected during offline recovery.
pub(in crate::sandbox::store::memory) fn observed_proof(
    proof: &AgentStartupReady,
) -> cma_operation_runner::original_open::OpenProof<'_> {
    cma_operation_runner::original_open::OpenProof {
        key: &proof.effect_key,
        digest: &proof.open_request_sha256,
        agent: proof.agent_id.as_str(),
        fence: proof.authority_fence,
        path: &proof.worktree_path,
        branch: &proof.worktree_branch,
        base: &proof.worktree_base_commit,
    }
}

impl StartupOpen {
    fn matches_claim(&self, claim: &AgentStartupClaim) -> bool {
        provenance(claim).is_some_and(|(runtime, provenance)| {
            runtime == self.runtime_id && provenance == self.provenance
        }) && self.worktree_id == claim.worktree.id
            && self.worktree_path == claim.worktree.path
            && targets_worktree(&self.payload, claim)
    }

    pub(in crate::sandbox::store::memory) fn resolved_skills(
        &self,
    ) -> Option<&[crate::sandbox::ResolvedAgentSkill]> {
        self.resolved_skills.as_deref()
    }

    pub(in crate::sandbox::store::memory) fn home_identity(&self) -> &str {
        &self.provenance.runtime.home_identity
    }

    /// Qualify the retained pin without requiring the original receiver to be online.
    // formal: open — Bind the exact persisted pin, Worktree, selected lease and optional Ready proof. | cma_operation_runner::original_open::offline_open_pin
    pub(in crate::sandbox::store::memory) fn offline_worktree_key(
        &self,
        home_identity: &str,
        workspace: &Workspace,
        tree: &Worktree,
        lease: Option<cma_operation_runner::original_open::StartupLease<'_>>,
        proof: Option<&AgentStartupReady>,
    ) -> Option<&str> {
        use cma_operation_runner::original_open::{OpenKey, OpenPin, offline_open_pin};
        let agent = tree.agent_id.as_ref()?;
        let original_fence = self.provenance.originating_fence;
        let key =
            crate::DeterministicKeyTree::new(agent.as_str(), &self.operation_id, original_fence)
                .supervisor_operation_key("open_agent_complete");
        let target = &self.payload.resources;
        let unmaterialized = format!("cma/{}", tree.name);
        let materialized = format!("{unmaterialized}-{key}");
        offline_open_pin(
            OpenPin {
                operation: &self.operation_id,
                origin: original_fence,
                key: &self.payload.rt_op_id,
                digest: &self.digest,
                sandbox: &self.provenance.runtime.sandbox_id,
                home: self.home_identity(),
                workspace: self.provenance.workspace_id.as_deref(),
                tree: self.worktree_id.as_str(),
                path: &self.worktree_path,
                branch: &self.worktree_branch,
                agent: target.agent_id.as_str(),
                target_workspace: &target.worktree.workspace,
                target_tree: &target.worktree.name,
                base: &target.base,
            },
            home_identity,
            observed_workspace(workspace),
            observed_tree(tree),
            OpenKey {
                effect: key.as_str(),
                unmaterialized: &unmaterialized,
                materialized: &materialized,
            },
            lease,
            proof.map(observed_proof),
        )
    }

    // formal: no decision — Pass the qualified pin, exact stored receipt and retained conversation to cma_operation_runner::original_open::offline_pinned_receipt, with identity validated by cma_operation_runner::original_open::original_open_receipt_validation.
    pub(in crate::sandbox::store::memory) fn check_offline_receipt(
        &self,
        agent: &Agent,
        receipt: Option<&crate::sandbox::agent_work::OriginalOpenReceipt>,
    ) -> Result<(), ()> {
        use cma_operation_runner::original_open::{StoredOpenReceipt, offline_pinned_receipt};

        offline_pinned_receipt(
            &self.payload.rt_op_id,
            &self.digest,
            receipt.map(|record| StoredOpenReceipt {
                record,
                key: &record.operation_id,
                digest: &record.request_sha256,
            }),
            agent.conversation.conversation_id.as_deref(),
            |receipt, conversation| receipt.matches(&agent.id, conversation),
        )
    }

    pub(in crate::sandbox::store::memory) fn matches_ready(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
    ) -> bool {
        self.matches_claim(claim) && self.digest == proof.open_request_sha256
    }
}

fn targets_worktree(payload: &OpenAgentCompletePayload, claim: &AgentStartupClaim) -> bool {
    payload.resources.worktree.workspace == claim.workspace.name
        && payload.resources.worktree.name == claim.worktree.name
        && payload.resources.base == claim.worktree.base_commit
        && Some(&payload.resources.base) == claim.workspace.resolved_commit.as_ref()
}

fn live_startup<'a>(
    state: &'a mut State,
    claim: &AgentStartupClaim,
) -> Result<&'a mut MemoryAgentStartup, SandboxStoreError> {
    if !startup::current_hierarchy(state, claim) {
        return Err(SandboxStoreError::Conflict);
    }
    let current = state
        .agent_startup
        .get_mut(&claim.agent.id)
        .ok_or(SandboxStoreError::Conflict)?;
    let now = startup::millis(std::time::SystemTime::now());
    if !current.receiver_matches(claim)
        || !current.lease.as_ref().is_some_and(|lease| {
            startup::lease_matches(lease, &claim.lease)
                && lease.lease_until_ms > now
                && lease.deadline_at_ms > now
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(current)
}

impl InMemorySandboxStore {
    /// Pin the rendered Open and receiver identity before dispatch under the live claim.
    pub fn pin_startup_open(
        &self,
        claim: &AgentStartupClaim,
        payload: &OpenAgentCompletePayload,
    ) -> Result<String, SandboxStoreError> {
        self.pin_startup_open_with_skills(claim, payload, None)
    }

    /// Pin the Open together with the skill material resolved for it.
    pub fn pin_startup_open_with_skills(
        &self,
        claim: &AgentStartupClaim,
        payload: &OpenAgentCompletePayload,
        resolved_skills: Option<&[crate::sandbox::ResolvedAgentSkill]>,
    ) -> Result<String, SandboxStoreError> {
        let key = claim
            .lease
            .effect_keys(claim.agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        if payload.rt_op_id != key.as_str()
            || payload.resources.agent_id.as_str() != claim.agent.id.as_str()
            || !targets_worktree(payload, claim)
        {
            return Err(SandboxStoreError::InvalidTransaction(
                "invalid Agent startup Open request",
            ));
        }
        let (runtime_id, provenance) = provenance(claim).ok_or(
            SandboxStoreError::InvalidTransaction("invalid Agent startup receiver"),
        )?;
        let digest = crate::profiles::content_digest(payload).map_err(invalid)?;
        let mut state = self.lock();
        let current = live_startup(&mut state, claim)?;
        let mut pin = StartupOpen {
            payload: payload.clone(),
            digest: digest.clone(),
            operation_id: claim.lease.op_id.clone(),
            runtime_id,
            provenance,
            worktree_id: claim.worktree.id.clone(),
            worktree_path: claim.worktree.path.clone(),
            worktree_branch: claim.worktree.branch.clone(),
            resolved_skills: resolved_skills.map(<[_]>::to_vec),
        };
        match &current.open {
            Some(existing) => {
                if pin.resolved_skills.is_none() {
                    pin.resolved_skills.clone_from(&existing.resolved_skills);
                }
                if existing.as_ref() != &pin {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            None => current.open = Some(Arc::new(pin)),
        }
        Ok(digest)
    }

    /// Recover the original rendered Open following a lost or uncertain reply.
    pub fn startup_open_payload(
        &self,
        claim: &AgentStartupClaim,
    ) -> Result<Option<OpenAgentCompletePayload>, SandboxStoreError> {
        let mut state = self.lock();
        let current = live_startup(&mut state, claim)?;
        match &current.open {
            Some(pin) if pin.matches_claim(claim) => Ok(Some(pin.payload.clone())),
            Some(_) => Err(SandboxStoreError::Conflict),
            None => Ok(None),
        }
    }
}

pub(in crate::sandbox::store::memory) fn valid_open(
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> bool {
    use cma_operation_runner::fenced_timeout::start_agent_rules::{
        startup_ready_receipt_matches, StartupReadyClaim, StartupReadyStore,
    };

    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let branch = format!("cma/{}-{key}", claim.worktree.name);
    startup_ready_receipt_matches(
        &StartupReadyClaim {
            agent_id: claim.agent.id.as_str(),
            open_key: key.as_str(),
            write_fence: claim.lease.op_fence,
            prior_generation: claim.agent.conversation.runtime_generation,
            worktree_path: &claim.worktree.path,
            worktree_branch: &branch,
            workspace_commit: claim.workspace.resolved_commit.as_deref(),
        },
        StartupReadyStore::Memory,
        proof,
    )
}

impl MemoryAgentStartup {
    pub(in crate::sandbox::store::memory) fn receiver_matches(
        &self,
        claim: &AgentStartupClaim,
    ) -> bool {
        claim.receiver_epoch == self.receiver_epoch
            && routed_epoch(&claim.agent.id, &claim.lease.owner_member) == Some(self.receiver_epoch)
    }
}
