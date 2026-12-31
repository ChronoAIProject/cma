//! Explicit fresh-event replacement of an already retired binding hierarchy.
//! Ordinary binding writes never use this transition. The adapter must atomically
//! retain the receipt/custody and fence the complete original hierarchy.
use super::authority_rules::{
    binding_generation_is_current, binding_preparation_is_current, binding_preparation_window_valid,
};
use super::{BindingState, BindingWork, ProvidedCredential, ProviderBinding};
use crate::{
    sandbox::{ProviderRequest, Sandbox},
    status::{SandboxStatus, WorkspaceStatus},
    workspace::Workspace,
};
use cma_types::DeterministicKeyTree;
use cma_types::{
    content_digest, seconds_from_rfc3339, CoreError, SandboxId, SubjectId, WorkspaceId,
};
use serde::{Deserialize, Serialize};

pub use super::retained_authority::BindingGenerationGuard;

/// A manager-authenticated ordinary event, pinned in the channel execution
/// journal before the preparation call. Arbitrary event JSON is not authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingPreparationIntent {
    pub version: u8,
    pub admission_id: String,
    pub target_id: String,
    pub request_hash: String,
    pub binding_id: String,
    pub owner: SubjectId,
    pub manager: SubjectId,
    pub generation: u64,
    pub binding_revision: u64,
    pub binding_digest: String,
    pub sandbox_digest: String,
    pub workspace_digest: String,
    pub admitted_at: i64,
    pub expires_at: i64,
}
impl BindingPreparationIntent {
    // formal: open — Prove the exact operation digest tuple and returned prefix.
    pub fn operation_id(&self) -> Result<String, CoreError> {
        content_digest(&(&self.admission_id, &self.target_id, &self.binding_id))
            .map(|hash| format!("bprep_{hash}"))
            .map_err(|_| invalid())
    }
    // formal: open — Prove the validated intent sent to the existing digest.
    pub fn fingerprint(&self) -> Result<String, CoreError> {
        self.validate()?;
        content_digest(self).map_err(|_| invalid())
    }
    // formal: open — Prove the exact retained preparation input and receipt shape checks.
    pub fn validate(&self) -> Result<(), CoreError> {
        if self.version != 1
            || !bounded_id(&self.admission_id)
            || !bounded_id(&self.target_id)
            || !super::validation::valid_id(&self.binding_id, 1)
            || !bounded_id(self.owner.as_str())
            || !bounded_id(self.manager.as_str())
            || self.generation == 0
            || self.binding_revision == 0
            || [
                &self.request_hash,
                &self.binding_digest,
                &self.sandbox_digest,
                &self.workspace_digest,
            ]
            .into_iter()
            .any(|hash| !valid_hash(hash))
            || !binding_preparation_window_valid(self.admitted_at, self.expires_at)
        {
            return Err(invalid());
        }
        Ok(())
    }
    // formal: open — Prove the inclusive start and exclusive expiry after validating the original intent.
    pub fn require_current(&self, now: i64) -> Result<(), CoreError> {
        self.validate()?;
        if !binding_preparation_is_current(self.admitted_at, self.expires_at, now) {
            return Err(conflict());
        }
        Ok(())
    }
}

/// One immutable receipt also archives the complete former binding generation.
/// No TTL: event expiry never makes the same operation eligible to allocate again.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingPreparationReceipt {
    pub version: u8,
    pub operation_id: String,
    pub intent: BindingPreparationIntent,
    pub previous: ProviderBinding,
    pub reserved: ProviderBinding,
    pub reserved_at: String,
}
impl BindingPreparationReceipt {
    // formal: open — Prove the exact retained preparation input and receipt shape checks.
    pub fn validate(&self) -> Result<(), CoreError> {
        self.intent.validate()?;
        self.previous.validate().map_err(|_| invalid())?;
        self.reserved.validate().map_err(|_| invalid())?;
        let now = unix_seconds(&self.reserved_at).ok_or_else(invalid)?;
        self.intent.require_current(now)?;
        if self.version != 1
            || self.operation_id != self.intent.operation_id()?
            || self.previous.binding_id != self.intent.binding_id
            || self.previous.owner != self.intent.owner
            || self.previous.manager != self.intent.manager
            || self.previous.generation != self.intent.generation
            || self.previous.revision != self.intent.binding_revision
            || content_digest(&self.previous).map_err(|_| invalid())? != self.intent.binding_digest
            || !eligible_binding(&self.previous)
        {
            return Err(invalid());
        }
        let expected = reserve(
            &self.previous,
            &self.intent,
            self.reserved.sandbox_id.clone(),
            self.reserved.workspace_id.clone(),
            self.reserved_at.clone(),
        )?;
        if self.reserved != expected {
            return Err(invalid());
        }
        Ok(())
    }
    /// Exact replay proves one reservation even after later lifecycle revisions.
    // formal: open — Prove exact replay equality with the retained preparation intent.
    pub fn matches(&self, intent: &BindingPreparationIntent) -> Result<(), CoreError> {
        self.validate()?;
        if &self.intent != intent {
            return Err(conflict());
        }
        Ok(())
    }
}

impl ProviderBinding {
    /// A dedicated transaction persists the reservation and archives the
    /// original sandbox and its storage history.
    // formal: open — Prove the original generation reservation and exact receipt after current hierarchy validation.
    pub fn prepare_retired_hierarchy<Request: ProviderRequest + Serialize>(
        &self,
        intent: &BindingPreparationIntent,
        sandbox: &Sandbox<Request>,
        workspace: &Workspace,
        credential: &ProvidedCredential,
        at: String,
    ) -> Result<BindingPreparationReceipt, CoreError> {
        self.require_retired_hierarchy(intent, sandbox, workspace, credential, &at)?;
        let operation_id = intent.operation_id()?;
        let (sandbox_id, workspace_id) = replacement_ids(self, &operation_id);
        let receipt = BindingPreparationReceipt {
            version: 1,
            operation_id,
            intent: intent.clone(),
            previous: self.clone(),
            reserved: reserve(self, intent, sandbox_id, workspace_id, at.clone())?,
            reserved_at: at,
        };
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: open — Prove the original complete retained authority and retired hierarchy checks.
    pub fn require_retired_hierarchy<Request: ProviderRequest + Serialize>(
        &self,
        intent: &BindingPreparationIntent,
        sandbox: &Sandbox<Request>,
        workspace: &Workspace,
        credential: &ProvidedCredential,
        at: &str,
    ) -> Result<(), CoreError> {
        let now = unix_seconds(at).ok_or_else(invalid)?;
        intent.require_current(now)?;
        self.validate().map_err(|_| invalid())?;
        let retired_at = sandbox
            .retired_at
            .as_deref()
            .and_then(unix_seconds)
            .ok_or_else(conflict)?;
        // The retired status establishes completion. Retained recovery
        // records and resource debt can still prevent replacement.
        if !eligible_binding(self)
            || intent.binding_id != self.binding_id
            || intent.owner != self.owner
            || intent.manager != self.manager
            || intent.generation != self.generation
            || intent.binding_revision != self.revision
            || intent.binding_digest != content_digest(self).map_err(|_| invalid())?
            || intent.sandbox_digest != content_digest(sandbox).map_err(|_| invalid())?
            || intent.workspace_digest != content_digest(workspace).map_err(|_| invalid())?
            || intent.admitted_at <= retired_at
            || credential.sha256() != self.key_sha256
            || sandbox.id != self.sandbox_id
            || sandbox.owner != self.owner
            || sandbox.status != SandboxStatus::Retired
            || sandbox.runtime.is_some()
            || sandbox
                .work
                .execution
                .is_some_and(|policy| policy.validate().is_err())
            || sandbox.lifecycle.home_recovery.is_some()
            || sandbox.lifecycle.unpublished_recovery.is_some()
            || sandbox.lifecycle.runtime_provision.is_some()
            || sandbox.lifecycle.suspended_runtime.is_some()
            || sandbox.lifecycle.checkpoint_capture.is_some()
            || sandbox.lifecycle.background_checkpoint.is_some()
            || sandbox
                .lifecycle
                .home
                .as_ref()
                .is_none_or(|home| !home.released || home.validate(&sandbox.id).is_err())
            || sandbox.credential.source != self.credential_source()
            || !sandbox.credential.validate()
            || sandbox.credential.pending.is_some()
            || !sandbox.credential.revoke_debt.is_empty()
            || workspace.id != self.workspace_id
            || workspace.sandbox_id != self.sandbox_id
            || workspace.owner != self.owner
            || !matches!(
                workspace.status,
                WorkspaceStatus::Ready | WorkspaceStatus::Removed
            )
            || workspace
                .work
                .execution
                .is_some_and(|policy| policy.validate().is_err())
        {
            return Err(conflict());
        }
        Ok(())
    }

    // formal: core — Apply binding_generation_is_current and map its sole refusal to the existing error.
    pub fn require_generation(&self, expected: Option<u64>) -> Result<(), CoreError> {
        if !binding_generation_is_current(
            self.generation,
            expected,
            self.generation_guard.is_some(),
        ) {
            return Err(conflict());
        }
        Ok(())
    }
}

// formal: open — Prove exact namespaced keys and original revision inputs to the identity derivation.
fn replacement_ids(current: &ProviderBinding, operation_id: &str) -> (SandboxId, WorkspaceId) {
    // The exact prior binding revision fences this reservation transaction.
    // Retrying the same preparation keeps the allocation targets reserved for it.
    let keys =
        DeterministicKeyTree::new(current.sandbox_id.as_str(), operation_id, current.revision);
    let sandbox = keys.provider_mutation_key("reserve_sandbox", current.sandbox_id.as_str(), 0);
    let workspace =
        keys.provider_mutation_key("reserve_workspace", current.workspace_id.as_str(), 0);
    (
        SandboxId(format!("sbx_{}", &sandbox.as_str()[..32])),
        WorkspaceId(format!("wks_{}", &workspace.as_str()[..32])),
    )
}

// formal: open — Prove the checked generation successor and new reserved hierarchy.
fn reserve(
    current: &ProviderBinding,
    intent: &BindingPreparationIntent,
    sandbox_id: SandboxId,
    workspace_id: WorkspaceId,
    at: String,
) -> Result<ProviderBinding, CoreError> {
    if sandbox_id == current.sandbox_id
        || workspace_id == current.workspace_id
        || !sandbox_id.as_str().starts_with("sbx_")
        || !workspace_id.as_str().starts_with("wks_")
    {
        return Err(invalid());
    }
    let mut next = current.clone();
    next.generation = current.generation.checked_add(1).ok_or_else(invalid)?;
    next.sandbox_id = sandbox_id;
    next.workspace_id = workspace_id;
    next.state = BindingState::Provisioning;
    next.work = BindingWork::ProvisionSandbox;
    next.generation_guard = Some(BindingGenerationGuard {
        generation: next.generation,
        operation_id: intent.operation_id()?,
    });
    next.advance_revision(at).map_err(|_| invalid())?;
    Ok(next)
}
// formal: open — Prove the complete retained binding eligibility.
fn eligible_binding(binding: &ProviderBinding) -> bool {
    matches!(
        binding.state,
        BindingState::Ready | BindingState::Failed { .. }
    ) && binding.work == BindingWork::Idle
        && binding.existing_agent.is_none()
        && binding.previous.is_none()
        && binding.profile.environment.is_some()
}
// formal: open — Prove the exact retained input grammar and 512-byte limit.
pub fn bounded_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-:.".contains(&byte))
}
// formal: core — Use the exact lowercase binding digest predicate.
pub fn valid_hash(value: &str) -> bool {
    super::validation::valid_sha256(value)
}
// formal: no decision — Construct the existing preparation conflict.
fn conflict() -> CoreError {
    CoreError::InvalidState("binding preparation authority changed or is not terminal".into())
}
// formal: no decision — Construct the existing invalid preparation refusal.
fn invalid() -> CoreError {
    CoreError::InvalidRequest("invalid binding preparation proof".into())
}

// formal: open — Prove exact time conversion and signed bounds.
fn unix_seconds(at: &str) -> Option<i64> {
    seconds_from_rfc3339(at).and_then(|value| value.try_into().ok())
}
