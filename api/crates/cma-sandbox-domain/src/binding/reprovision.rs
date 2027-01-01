//! Explicit fresh-event replacement of an already retired binding hierarchy.
//! Ordinary binding writes never use this transition. The adapter must atomically
//! retain the receipt/custody and fence the complete original hierarchy.
use super::authority_rules::{binding_generation_is_current, binding_replacement_is_eligible};
use super::{BindingState, BindingWork, ProvidedCredential, ProviderBinding};
use crate::{
    sandbox::{ProviderRequest, Sandbox},
    status::{SandboxStatus, WorkspaceStatus},
    workspace::Workspace,
};
use cma_types::DeterministicKeyTree;
use cma_types::{content_digest, CoreError, SandboxId, SubjectId, WorkspaceId};
use serde::{Deserialize, Serialize};

pub use super::retained_authority::BindingGenerationGuard;

#[path = "reprovision_input.rs"]
mod reprovision_input;
pub use reprovision_input::{bounded_id, check_preparation_intent, unix_seconds, PreparationIntentInput};
use reprovision_input::{INVALID_PREPARATION_PROOF, PREPARATION_AUTHORITY_CHANGED};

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
    // formal: core — Validate the original preparation fields. | binding::reprovision::reprovision_input::check_preparation_intent
    pub fn validate(&self) -> Result<(), CoreError> {
        check_preparation_intent(self.validation_input(), None)
    }
    // formal: core — Validate the original preparation fields before checking the supplied time. | binding::reprovision::reprovision_input::check_preparation_intent
    pub fn require_current(&self, now: i64) -> Result<(), CoreError> {
        check_preparation_intent(self.validation_input(), Some(now))
    }

    // formal: no decision — Borrow the original fields for preparation validation.
    fn validation_input(&self) -> PreparationIntentInput<'_> {
        PreparationIntentInput {
            version: self.version,
            admission_id: self.admission_id.as_str(),
            target_id: self.target_id.as_str(),
            binding_id: self.binding_id.as_str(),
            owner: self.owner.as_str(),
            manager: self.manager.as_str(),
            generation: self.generation,
            binding_revision: self.binding_revision,
            request_hash: self.request_hash.as_str(),
            binding_digest: self.binding_digest.as_str(),
            sandbox_digest: self.sandbox_digest.as_str(),
            workspace_digest: self.workspace_digest.as_str(),
            admitted_at: self.admitted_at,
            expires_at: self.expires_at,
        }
    }
}

/// One immutable receipt also archives the complete former binding generation.
/// No TTL: event expiry never makes the same operation eligible to allocate again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
// formal: core — Test the original status, work and retained field presence. | binding::authority_rules::binding_replacement_is_eligible
fn eligible_binding(binding: &ProviderBinding) -> bool {
    binding_replacement_is_eligible(
        &binding.state,
        binding.work,
        binding.existing_agent.is_some(),
        binding.previous.is_some(),
        binding.profile.environment.is_some(),
    )
}
// formal: core — Use the exact lowercase binding digest predicate.
pub fn valid_hash(value: &str) -> bool {
    super::validation::valid_sha256(value)
}
// formal: no decision — Construct the existing preparation conflict.
fn conflict() -> CoreError {
    CoreError::InvalidState(PREPARATION_AUTHORITY_CHANGED.into())
}
// formal: no decision — Construct the existing invalid preparation refusal.
fn invalid() -> CoreError {
    CoreError::InvalidRequest(INVALID_PREPARATION_PROOF.into())
}
