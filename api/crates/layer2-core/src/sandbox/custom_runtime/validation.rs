use super::{
    invalid, SandboxCustomRuntimeMigration, SandboxCustomRuntimeOrigin, SandboxCustomRuntimeState,
};
use crate::sandbox::{Sandbox, SandboxModelError};
use crate::seconds_from_rfc3339;
use cma_sandbox_domain::custom_runtime_validation::{
    custom_admitted_update_valid, custom_binding_action, custom_home_identity,
    custom_migration_request, custom_origin_identity, custom_pending_update_valid,
    custom_repository, custom_repository_matches, custom_repository_size,
    custom_runtime_validation, custom_state_source, custom_state_valid, retained_custom_binding,
    CustomBindingAction, CustomRuntimeState, RuntimeProfileIdentity, RuntimeUpdateRequest,
};
use layer3_adapter::{
    agent_sandbox::retained_native_claim_matches, observe_prepared_volume_receipt,
    same_prepared_volume_receipt, same_volume_request,
};

impl SandboxCustomRuntimeOrigin {
    // formal: open — Recheck original Home authority before the exact parent profile and retained records. | Provider validation and typed Home observations | custom_origin_identity and custom_home_identity qualify the parent; same_volume_request, same_prepared_volume_receipt and retained_native_claim_matches compare the original records. | sandbox::custom_runtime::refusal_tests::custom_runtime_fails_closed_on_malformed_retained_authority
    pub(super) fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        let home = sandbox.lifecycle.home.as_ref().ok_or_else(invalid)?;
        let claim = home.native_claim().ok_or_else(invalid)?;
        let authority = self
            .home
            .receipt
            .native_authority
            .as_ref()
            .ok_or_else(invalid)?;
        self.home.request.validate().map_err(|_| invalid())?;
        self.home
            .receipt
            .validate_for(&self.home.request)
            .map_err(|_| invalid())?;
        if !custom_origin_identity(
            RuntimeProfileIdentity {
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
                profile: self.profile_id.as_str(),
                revision: self.profile_revision,
                digest: &self.profile_digest,
                image: Some(&self.profile_image),
            },
            RuntimeProfileIdentity {
                sandbox: sandbox.id.as_str(),
                owner: sandbox.owner.as_str(),
                profile: sandbox.profile.id.as_str(),
                revision: sandbox.profile.revision,
                digest: &sandbox.profile.digest,
                image: sandbox.profile.content.runtime_image.as_deref(),
            },
        ) || repository(&self.profile_image).is_none()
            || !custom_home_identity(
                sandbox.id.as_str(),
                &self.home.request.sandbox_id,
                self.home.request.policy.is_native_vct(),
            )
            || !same_volume_request(&home.request, &self.home.request)
            || !home.receipt.as_ref().is_some_and(|recorded| {
                same_prepared_volume_receipt(
                    &observe_prepared_volume_receipt(recorded),
                    &observe_prepared_volume_receipt(&self.home.receipt),
                )
            })
            || !retained_native_claim_matches(claim, &authority.claim)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl SandboxCustomRuntimeMigration {
    // formal: open — Validate the complete original origin, then the owner request, source repository and target repository. | Validated origin and pin parsing | custom_migration_request and custom_repository_matches preserve the original key, revision and qualified repositories. | sandbox::custom_runtime::refusal_tests::custom_runtime_rejects_unapproved_mutable_wrong_family_and_stale_requests_atomically
    pub(super) fn validate_for(&self, sandbox: &Sandbox) -> Result<(), SandboxModelError> {
        self.origin.validate_for(sandbox)?;
        if !custom_migration_request(&self.request_key, self.expected_revision, sandbox.revision) {
            return Err(invalid());
        }
        let expected = repository(&self.expected_image);
        let original = repository(&self.origin.profile_image);
        if !custom_repository_matches(original, expected) {
            return Err(invalid());
        }
        let target = repository(&self.target_image);
        if !custom_repository_matches(repository(&self.origin.profile_image), target) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Sandbox {
    // formal: open — An absent record succeeds and a present one retains the original validation result. | Stored optional custom runtime state | custom_runtime_validation forwards the exact result of validate_present_custom_runtime. | sandbox::custom_runtime::refusal_tests::custom_runtime_legacy_profile_fallback_remains_readable
    pub(in crate::sandbox) fn validate_custom_runtime(&self) -> Result<(), SandboxModelError> {
        custom_runtime_validation(
            self.lifecycle
                .custom_runtime
                .as_ref()
                .map(|state| self.validate_present_custom_runtime(state)),
        )
    }

    // formal: open — Recheck the recorded migration, completion, admitted request and any retained runtime in order. | Original request, clock parser and retained Sandbox state | custom_state_source, custom_state_valid, custom_pending_update_valid, custom_admitted_update_valid, custom_binding_action and retained_custom_binding select the original pin and custody. | sandbox::custom_runtime::refusal_tests::custom_runtime_fails_closed_on_malformed_retained_authority
    fn validate_present_custom_runtime(
        &self,
        state: &SandboxCustomRuntimeState,
    ) -> Result<(), SandboxModelError> {
        state.migration.validate_for(self)?;
        let expected = &state.migration.expected_image;
        let target = &state.migration.target_image;
        if !custom_state_source(
            state.source_generation,
            self.lifecycle.runtime_generation_high_water,
            expected,
            target,
        ) || !custom_state_valid(CustomRuntimeState {
            expected,
            target,
            effective: &state.effective_image,
            completion: state
                .completed_at
                .as_deref()
                .map(|at| seconds_from_rfc3339(at).is_some()),
        }) {
            return Err(invalid());
        }

        let pending = state.completed_at.is_none();
        let request = self.runtime_update_request();
        if !custom_pending_update_valid(
            pending,
            request.map(|request| RuntimeUpdateRequest {
                automatic: request.automatic,
                image: &request.target_version,
                completed: request.completed_at.is_some(),
            }),
            target,
        ) || !custom_admitted_update_valid(
            pending,
            self.admitted_runtime_update_target(),
            &state.effective_image,
            target,
        ) {
            return Err(invalid());
        }

        if let Some(binding) = self.retained_runtime_binding() {
            let authority = state
                .migration
                .origin
                .home
                .receipt
                .native_authority
                .as_ref()
                .ok_or_else(invalid)?;
            let name = authority
                .claim
                .sandbox_name
                .as_deref()
                .ok_or_else(invalid)?;
            let required = format!("agent-sandbox:{name}:{}", authority.sandbox_uid);
            match custom_binding_action(
                &binding.runtime_id,
                &required,
                &binding.runtime_version,
                &state.effective_image,
                target,
                pending,
            ) {
                CustomBindingAction::Refuse => return Err(invalid()),
                CustomBindingAction::Keep => {}
                CustomBindingAction::CheckSuccessor => {
                    if !retained_custom_binding(
                        self.status,
                        self.admitted_runtime_update_target() == Some(target.as_str()),
                        request.is_some_and(|request| request.started_at.is_some()),
                        state.source_generation,
                        binding.provision_generation,
                    ) {
                        return Err(invalid());
                    }
                }
            }
        }
        Ok(())
    }
}

// formal: open — Keep the pinned image's repository only when the final component has no tag. | Platform image validation and original string splits | custom_repository_size bounds the original bytes and custom_repository checks the exact final component. | sandbox::custom_runtime::validation::tests::repository_keeps_registry_ports_and_refuses_component_tags
fn repository(image: &str) -> Option<&str> {
    if !custom_repository_size(image.len()) || !crate::profiles::valid_runtime_image(image) {
        return None;
    }
    let (repository, _) = image.rsplit_once("@sha256:")?;
    let component = repository.rsplit('/').next()?;
    custom_repository(Some((repository, component.as_bytes())))
}

#[cfg(test)]
mod tests {
    #[test]
    fn repository_keeps_registry_ports_and_refuses_component_tags() {
        use super::repository;

        let digest = "a".repeat(64);
        let base = "registry.example:5000/team/runtime";
        assert_eq!(repository(&format!("{base}@sha256:{digest}")), Some(base));
        assert_eq!(repository(&format!("{base}:tag@sha256:{digest}")), None);
        assert_eq!(
            repository(&format!("{base}@sha256:{}", "a".repeat(63))),
            None
        );

        let edge = "x".repeat(440);
        let past = "x".repeat(441);
        assert_eq!(
            repository(&format!("{edge}@sha256:{digest}")),
            Some(edge.as_str())
        );
        assert_eq!(repository(&format!("{past}@sha256:{digest}")), None);
    }
}
