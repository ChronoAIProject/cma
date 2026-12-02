use super::{holds_execution, operation_custody_key, InMemorySandboxStore};
use crate::operation_keys::DeterministicKeyTree;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS};
use crate::sandbox::{Agent, AgentStatus, Sandbox, Worktree};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction};
use std::collections::BTreeSet;

impl InMemorySandboxStore {
    /// Bind the exact retained cohort and payload to the first receiver admitted
    /// for this operation. Retries may repeat that dispatch under current custody.
    pub fn numbered_revive_dispatch(
        &self,
        expected: &Sandbox,
        lease: &ActiveOpLease,
        now_ms: i64,
        participants: &[(Agent, Worktree)],
        dispatch: (&RuntimeHandle, &RuntimeIdentity, &str),
    ) -> Result<(), SandboxStoreError> {
        let (runtime, receiver, payload_sha256) = dispatch;
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&expected.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if current != expected
            || lease.op_kind != MajorOpKind::ReviveSandbox
            || !holds_execution(current, lease, now_ms)
            || participants.len() > MAX_SANDBOX_LIFECYCLE_AGENTS
        {
            return Err(SandboxStoreError::Conflict);
        }
        let source = current
            .retained_runtime_binding()
            .ok_or(SandboxStoreError::Conflict)?;
        let home = current
            .retained_home_recovery()
            .ok_or(SandboxStoreError::Conflict)?;
        current
            .verify_revive_home(home, lease)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let key = operation_custody_key(&expected.id, lease);
        let permit = state
            .sandbox_numbered_retained_permits
            .get(&key)
            .ok_or(SandboxStoreError::Conflict)?;
        let resume_key = DeterministicKeyTree::new(current.id.as_str(), &key.1, key.2)
            .supervisor_operation_key("revive.resume");
        if runtime.0 != source.runtime_id
            || !matches!(permit.action, RuntimeTransitionAction::Resume)
            || &permit.runtime != runtime
            || Some(permit.generation) != source.provision_generation
            || permit.operation_id != resume_key.as_str()
            || permit.controller_uid.is_empty()
            || current
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.receipt.as_ref())
                .and_then(|receipt| receipt.native_authority.as_ref())
                .is_some_and(|authority| authority.sandbox_uid != permit.controller_uid)
            || permit.resource_version.is_empty()
            || receiver.sandbox_id != current.id.as_str()
            || receiver.generation != current.lifecycle.runtime_generation_high_water
            || receiver.generation <= home.source_generation
            || receiver.home_identity != home.home_identity
            || source.boot_id.as_ref() == Some(&receiver.boot_id)
            || !lower_hex(&receiver.boot_id, 32)
            || !lower_hex(payload_sha256, 64)
        {
            return Err(SandboxStoreError::Conflict);
        }

        let live = state
            .agents
            .values()
            .filter(|agent| agent.sandbox_id == current.id && current.restores_agent(agent));
        let mut seen = BTreeSet::new();
        if participants.len() != live.count()
            || participants.iter().any(|(agent, worktree)| {
                agent.status != AgentStatus::Paused
                    || agent.sandbox_id != current.id
                    || agent.owner != current.owner
                    || !current.restores_agent(agent)
                    || state.agents.get(&agent.id) != Some(agent)
                    || state.worktrees.get(&worktree.id) != Some(worktree)
                    || agent.validate_prerequisites(worktree).is_err()
                    || !seen.insert(&agent.id)
            })
        {
            return Err(SandboxStoreError::Conflict);
        }
        let admitted = (runtime.clone(), receiver.clone(), payload_sha256.to_owned());
        let dispatches = &mut state.sandbox_numbered_revive_dispatch;
        if let Some(stored) = dispatches.get(&key) {
            return if stored == &admitted {
                Ok(())
            } else {
                Err(SandboxStoreError::Conflict)
            };
        }
        dispatches.retain(|(id, _, _), _| id != &expected.id);
        dispatches.insert(key, admitted);
        Ok(())
    }
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
