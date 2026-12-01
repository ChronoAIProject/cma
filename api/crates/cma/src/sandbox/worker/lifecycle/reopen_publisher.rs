use std::collections::BTreeMap;

use layer2_core::sandbox::store::{SandboxStoreError, WorktreeStore};
use layer2_core::sandbox::{Agent, Worktree, WorktreeStatus};

use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

use super::native_pause_revive::{RetainedReviveBatch, VerifiedReviveBatch};
use super::reopen_owned::{ReopenAttempt, ReopenAuthority};
use super::support::model_error;
use super::SandboxWorker;

impl SandboxWorker {
    pub(super) async fn lifecycle_worktrees(
        &self,
        agents: &[&Agent],
    ) -> Result<BTreeMap<layer2_core::AgentId, Worktree>, SandboxStoreError> {
        let mut worktrees = BTreeMap::new();
        for agent in agents {
            let worktree =
                WorktreeStore::get_worktree(self.dependencies.store.as_ref(), &agent.worktree_id)
                    .await?
                    .ok_or(SandboxStoreError::NotFound)?;
            if worktree.status != WorktreeStatus::Ready
                || agent.validate_prerequisites(&worktree).is_err()
            {
                return Err(SandboxStoreError::Corrupt(
                    "restored agent worktree lineage is invalid".into(),
                ));
            }
            worktrees.insert(agent.id.clone(), worktree);
        }
        Ok(worktrees)
    }
}

impl RetainedReviveBatch {
    pub(in crate::sandbox) async fn publish(
        self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        now_ms: i64,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use sha2::{Digest, Sha256};

        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let result = format!("{:x}", Sha256::digest(encoded));
        let credential = self
            .credential_custody
            .as_ref()
            .map(|(custody, authority)| {
                (
                    custody.as_ref(),
                    authority,
                    self.dispatched.credential_plan().clone(),
                )
            });
        store
            .publish_retained_revive(ctx, &self.payload_sha256, &result, credential, |current| {
                if current.sandbox.credential != self.credential
                    || current.credential_renewal
                        != self
                            .renewed_credential
                            .as_ref()
                            .map(|authority| authority.generation)
                {
                    return Err(SandboxStoreError::Conflict);
                }
                let authority = ReopenAuthority {
                    lease: &current.lease,
                    originating_fence: ctx.lease.originating_fence(),
                    owner_epoch: ctx.owner_epoch,
                    runtime: current.receiver,
                    attempt: ReopenAttempt::Revive,
                    now_ms,
                };
                let verified = self
                    .dispatched
                    .verify_publication(&authority, &current.runtime, &current.agents)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                if let Some(authority) = &self.renewed_credential {
                    let issued = current
                        .issued_credential
                        .as_ref()
                        .ok_or(SandboxStoreError::Conflict)?;
                    let scope = current
                        .admitted_credential_scope
                        .as_deref()
                        .ok_or(SandboxStoreError::Conflict)?;
                    current
                        .sandbox
                        .validate_replacement_service_access_credential(
                            authority, issued, scope, now_ms,
                        )
                        .map_err(model_error)?;
                }
                let reopen = VerifiedReviveBatch {
                    sandbox: current.sandbox,
                    agents: current.agents,
                    runtime: authority.runtime,
                    handle: current.runtime,
                    renewed_credential: self.renewed_credential,
                    verified,
                };
                let mutation = reopen.prepare_publication(at)?;
                let attachments = reopen
                    .agents
                    .iter()
                    .filter_map(|agent| {
                        let prior_stream = current.output_streams.get(&agent.id).copied();
                        reopen
                            .verified
                            .attachment_identity(&agent.id, prior_stream)
                            .map(|identity| (agent.id.clone(), identity))
                    })
                    .collect();
                Ok((
                    mutation,
                    reopen.verified.acknowledged_tombstones().to_vec(),
                    attachments,
                ))
            })
            .await
    }
}
