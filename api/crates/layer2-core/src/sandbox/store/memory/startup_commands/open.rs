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
    pub(in crate::sandbox::store::memory) fn offline_worktree_key(
        &self,
        home_identity: &str,
        workspace: &Workspace,
        tree: &Worktree,
        lease: Option<&crate::sandbox::lifecycle::ActiveOpLease>,
        proof: Option<&AgentStartupReady>,
    ) -> Option<&str> {
        let agent = tree.agent_id.as_ref()?;
        let original_fence = self.provenance.originating_fence;
        let key =
            crate::DeterministicKeyTree::new(agent.as_str(), &self.operation_id, original_fence)
                .supervisor_operation_key("open_agent_complete");
        let target = &self.payload.resources;
        let unmaterialized_branch = format!("cma/{}", tree.name);
        let materialized_branch = format!("{unmaterialized_branch}-{key}");
        let branch_matches = match tree.status {
            crate::sandbox::WorktreeStatus::Creating | crate::sandbox::WorktreeStatus::Failed => {
                tree.branch == unmaterialized_branch
            }
            crate::sandbox::WorktreeStatus::Ready => tree.branch == materialized_branch,
            crate::sandbox::WorktreeStatus::Removing | crate::sandbox::WorktreeStatus::Removed => {
                tree.branch == materialized_branch || tree.branch == unmaterialized_branch
            }
        };
        (original_fence > 0
            && !self.operation_id.is_empty()
            && self.payload.rt_op_id == key.as_str()
            && self.provenance.runtime.sandbox_id == tree.sandbox_id.as_str()
            && self.home_identity() == home_identity
            && self.provenance.workspace_id.as_deref() == Some(workspace.id.as_str())
            && self.worktree_id == tree.id
            && self.worktree_path == tree.path
            && self.worktree_branch == unmaterialized_branch
            && branch_matches
            && target.agent_id.as_str() == agent.as_str()
            && target.worktree.workspace == workspace.name
            && target.worktree.name == tree.name
            && !target.base.is_empty()
            && target.base == tree.base_commit
            && workspace.resolved_commit.as_ref() == Some(&target.base)
            && lease.is_none_or(|lease| {
                self.operation_id == lease.op_id && original_fence == lease.originating_fence()
            })
            && proof.is_none_or(|proof| {
                proof.effect_key == self.payload.rt_op_id
                    && proof.open_request_sha256 == self.digest
            }))
        .then_some(self.payload.rt_op_id.as_str())
    }

    pub(in crate::sandbox::store::memory) fn matches_offline_receipt(
        &self,
        agent: &Agent,
        receipt: &crate::sandbox::agent_work::OriginalOpenReceipt,
    ) -> bool {
        receipt.operation_id == self.payload.rt_op_id
            && receipt.request_sha256 == self.digest
            && agent
                .conversation
                .conversation_id
                .as_deref()
                .is_some_and(|conversation| receipt.matches(&agent.id, conversation))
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
    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    proof.agent_id == claim.agent.id
        && proof.effect_key == key.as_str()
        && proof.open_request_sha256.len() == 64
        && proof
            .open_request_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && proof.authority_fence == claim.lease.op_fence
        && claim
            .agent
            .conversation
            .runtime_generation
            .unwrap_or_default()
            .checked_add(1)
            == Some(proof.runtime_generation)
        && !proof.conversation_id.is_empty()
        && proof.conversation_id.len() <= 512
        && proof.conversation_id.trim() == proof.conversation_id
        && !proof.conversation_id.chars().any(char::is_control)
        && proof.worktree_path == claim.worktree.path
        && proof.worktree_branch == format!("cma/{}-{key}", claim.worktree.name)
        && claim.workspace.resolved_commit.as_ref() == Some(&proof.worktree_base_commit)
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
