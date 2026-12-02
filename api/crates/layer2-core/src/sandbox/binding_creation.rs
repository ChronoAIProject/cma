use super::binding::{BindingAdmissionFence, ProviderBinding};
use super::service::{policy_error, store_error};
use super::store::{
    BindingSandboxRetirement, BindingSandboxRetirementRole, SandboxAdmission, SandboxAdmissionName,
    SandboxAdmissionResult, SandboxStoreError,
};
use super::*;
use crate::profiles::{ModelAccess, SandboxProfileRevision, SandboxProfileSnapshot};

impl SandboxService {
    pub(crate) async fn create_for_binding(
        &self,
        binding: &ProviderBinding,
        revision: &SandboxProfileRevision,
    ) -> Result<Sandbox, SandboxServiceError> {
        let content = &revision.content;
        let at = crate::now_rfc3339();
        let candidate = Sandbox {
            id: binding.sandbox_id.clone(),
            owner: binding.owner.clone(),
            name: format!(
                "binding-{}",
                binding
                    .sandbox_id
                    .as_str()
                    .chars()
                    .take(48)
                    .collect::<String>()
            ),
            origin: SandboxOrigin::Manual,
            profile: SandboxProfileSnapshot::from(revision),
            status: SandboxStatus::Provisioning,
            failure: None,
            runtime: None,
            credential: SandboxCredentialState {
                source: binding.credential_source(),
                service_grants: vec![],
                service_scope: None,
                reaches: content.service_scopes().to_vec(),
                key_generation: 0,
                delivered: false,
                current: None,
                pending: None,
                revoke_debt: vec![],
                sign_in: match content.model_access {
                    ModelAccess::ChronoaiManaged => SandboxSignInState::NotRequired,
                    ModelAccess::OwnCredentials => SandboxSignInState::Required,
                },
            },
            work: SandboxWorkState::settled(at.clone()),
            limits: SandboxLimits {
                max_workspaces: content.max_workspaces,
                max_agents_per_workspace: content.max_agents_per_workspace,
            },
            lifecycle: Default::default(),
            last_activity_at: at.clone(),
            created_at: at.clone(),
            updated_at: at.clone(),
            retired_at: None,
            purge_after: None,
            revision: 1,
        };
        let fence = BindingAdmissionFence::environment(binding);
        fence
            .require_sandbox(binding, &candidate)
            .map_err(store_error)?;
        let confirm_replay = |existing: Sandbox| {
            fence
                .require_sandbox(binding, &existing)
                .map_err(store_error)?;
            if existing.profile != SandboxProfileSnapshot::from(revision) {
                return Err(SandboxServiceError::Corrupt(
                    "binding profile identity changed".into(),
                ));
            }
            Ok(existing)
        };
        if let Some(existing) = self
            .store
            .get_sandbox(&candidate.id)
            .await
            .map_err(store_error)?
        {
            return confirm_replay(existing);
        }
        let policy = self
            .policy
            .current_sandbox_policy()
            .await
            .map_err(policy_error)?;
        let name = SandboxAdmissionName::Exact(candidate.name.clone());
        let mut admission =
            SandboxAdmission::new(candidate, name, policy.max_sandboxes_per_owner, at)
                .map_err(store_error)?;
        admission.binding = Some(fence.clone());
        match self.store.admit_sandbox(admission).await {
            Ok(SandboxAdmissionResult::Created(value)) => Ok(value),
            Ok(SandboxAdmissionResult::Existing(value)) => confirm_replay(value),
            Err(SandboxStoreError::Duplicate) => {
                let existing = self
                    .store
                    .get_sandbox(&binding.sandbox_id)
                    .await
                    .map_err(store_error)?
                    .ok_or_else(|| store_error(SandboxStoreError::Duplicate))?;
                let existing = confirm_replay(existing)?;
                tracing::debug!(sandbox_id = %existing.id, "replayed concurrent binding sandbox admission");
                Ok(existing)
            }
            Err(error) => Err(store_error(error)),
        }
    }
}

impl SandboxService {
    pub(crate) async fn retire_for_binding(
        &self,
        binding: &ProviderBinding,
        id: &crate::SandboxId,
    ) -> Result<bool, SandboxServiceError> {
        let (role, operation_id) = binding.sandbox_retirement_authority(id).map_err(|error| {
            if error == SandboxStoreError::Conflict {
                SandboxServiceError::InvalidState
            } else {
                store_error(error)
            }
        })?;
        let Some(sandbox) = self.store.get_sandbox(id).await.map_err(store_error)? else {
            return Ok(true);
        };
        if sandbox.owner != binding.owner
            || sandbox.credential.source != binding.credential_source()
        {
            return Err(SandboxServiceError::Forbidden);
        }
        if sandbox.status == SandboxStatus::Retired {
            return Ok(true);
        }
        if sandbox.status == SandboxStatus::Retiring {
            return Ok(false);
        }
        let sealed = self
            .store
            .retire_binding_sandbox(&BindingSandboxRetirement {
                binding: BindingAdmissionFence::environment(binding),
                role,
                sandbox,
                operation_id,
                requested_at: crate::now_rfc3339(),
            })
            .await
            .map_err(store_error)?;
        Ok(sealed.status == SandboxStatus::Retired)
    }
}

impl ProviderBinding {
    /// Bind retirement to the target role and generation across cleanup stages.
    pub(super) fn sandbox_retirement_authority(
        &self,
        id: &crate::SandboxId,
    ) -> Result<(BindingSandboxRetirementRole, String), SandboxStoreError> {
        use super::binding::{BindingState, BindingWork};

        self.validate().map_err(SandboxStoreError::Corrupt)?;
        if self.existing_agent.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let (role, role_key, generation) = match self.work {
            BindingWork::RetireCurrentConversations | BindingWork::RetireCurrentSandbox
                if self.state == BindingState::Retired && self.sandbox_id == *id =>
            {
                (
                    BindingSandboxRetirementRole::Current,
                    "current",
                    self.generation,
                )
            }
            BindingWork::RetirePreviousConversations | BindingWork::RetirePreviousSandbox => {
                let previous = self
                    .previous
                    .as_ref()
                    .filter(|old| old.retire_sandbox && old.sandbox_id == *id)
                    .ok_or(SandboxStoreError::Conflict)?;
                (
                    BindingSandboxRetirementRole::Previous,
                    "previous",
                    previous.generation,
                )
            }
            _ => return Err(SandboxStoreError::Conflict),
        };
        let target = crate::profiles::content_digest(&(&self.binding_id, role_key, generation, id))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let operation_id = crate::DeterministicKeyTree::ingress_scope_key(
            self.owner.as_str(),
            "binding-retire-sandbox",
            &target,
        );
        Ok((role, operation_id))
    }
}

impl BindingSandboxRetirement {
    /// Qualify the binding and Sandbox snapshots read by the sealing store.
    pub fn require_binding_authority(
        &self,
        binding: &ProviderBinding,
        actual: &Sandbox,
    ) -> Result<(), SandboxStoreError> {
        if self.binding != BindingAdmissionFence::environment(binding)
            || self.sandbox.id != actual.id
            || self.sandbox.owner != binding.owner
            || actual.owner != binding.owner
            || actual.credential.source != binding.credential_source()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let (role, operation_id) = binding.sandbox_retirement_authority(&actual.id)?;
        if self.role != role || self.operation_id != operation_id {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}
