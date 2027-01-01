use cma_types::{SandboxId, SubjectId};

use crate::execution::ProvisioningExecution;
use crate::sandbox::{ProviderRequest, Sandbox};
use crate::store::SandboxStoreError;
use crate::create_record;

use super::sandbox_rules::{check_direct_sandbox_admission, maintenance_candidate, sandbox_name_reserved};
use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: blocked — HashMap supplies each stored key and the corresponding Sandbox row. | maintenance_candidate_rule
    pub fn sandbox_maintenance_values(&self) -> Result<Vec<(String, SandboxId)>, SandboxStoreError> {
        let mut values = Vec::new();
        for (stored, sandbox) in &self.sandboxes {
            let selected = maintenance_candidate(sandbox.status, stored.as_str(), sandbox.id.as_str())
                .map_err(|message| SandboxStoreError::Corrupt(message.into()))?;
            if selected {
                values.push((sandbox.id.to_string(), sandbox.id.clone()));
            }
        }
        Ok(values)
    }

    // formal: blocked — HashMap supplies every retained Sandbox to the name reservation test. | sandbox_name_reserved_rule
    pub fn sandbox_name_in_use(&self, owner: &SubjectId, name: &str) -> bool {
        self.sandboxes.values().any(|stored| {
            sandbox_name_reserved(
                stored.owner.as_str(),
                &stored.name,
                owner.as_str(),
                name,
                stored.retired_at.is_some(),
            )
        })
    }

    // formal: blocked — HashMap supplies the existing name reservation and key after admission. | direct_sandbox_admission_rule, sandbox_name_reserved_rule, reserved_creation_rule
    pub fn create_sandbox(&mut self, sandbox: Sandbox<Request>) -> Result<(), SandboxStoreError> {
        check_direct_sandbox_admission(
            sandbox.lifecycle.custom_runtime.is_some(),
            sandbox.lifecycle.runtime_migration_admission.is_some(),
            !sandbox.credential.service_grants.is_empty(),
            sandbox.credential.service_scope.is_some(),
            sandbox.origin.replay_key().is_some(),
        )?;
        let reserved = self.sandbox_name_in_use(&sandbox.owner, &sandbox.name);
        let id = sandbox.id.clone();
        create_record!(self, sandboxes, id, sandbox, reserved)
    }
}

impl<Request: Clone> MemoryState<Request> {
    // formal: no decision — Clone the record at the caller’s exact key.
    pub fn get_sandbox(&self, id: &SandboxId) -> Option<Sandbox<Request>> {
        self.sandboxes.get(id).cloned()
    }

    // formal: blocked — HashMap supplies the Sandbox rows, cloned with their selected record keys. | store_page_key_rule
    pub fn sandbox_page_values(&self, owner: &SubjectId) -> Vec<(String, Sandbox<Request>)> {
        self.sandboxes
            .values()
            .filter_map(|sandbox| {
                let key = crate::store::store_page_key(
                    sandbox.owner.as_str(),
                    owner.as_str(),
                    sandbox.id.as_str(),
                )?;
                Some((key.to_owned(), sandbox.clone()))
            })
            .collect()
    }
}

impl<Request: ProviderRequest> MemoryState<Request> {
    // formal: open — Prove the two retained runtime records and five aggregate successor checks before guarded_save_rule.
    pub fn save_sandbox(
        &mut self,
        expected_revision: u64,
        sandbox: Sandbox<Request>,
    ) -> Result<(), SandboxStoreError> {
        let id = sandbox.id.clone();
        let guarded = self.sandboxes.get(&id).map(|current| {
            let changes_protected_fields = !crate::store::store_parent_matches(
                current.owner.as_str(),
                sandbox.owner.as_str(),
            )
                || current.lifecycle.custom_runtime != sandbox.lifecycle.custom_runtime
                || current.lifecycle.runtime_migration_admission
                    != sandbox.lifecycle.runtime_migration_admission
                || current
                    .validate_retirement_archive_successor(&sandbox)
                    .is_err()
                || current.validate_service_access_successor(&sandbox).is_err()
                || current
                    .validate_unpublished_recovery_save(&sandbox)
                    .is_err()
                || ProvisioningExecution::validate_successor(
                    current.work.execution,
                    sandbox.work.execution,
                )
                .is_err()
                || current
                    .validate_checkpoint_capture_successor(&sandbox)
                    .is_err()
                || !current.origin.matches_retained(&sandbox.origin)
                || current
                    .validate_runtime_generation_successor(&sandbox)
                    .is_err();
            if changes_protected_fields {
                Err(SandboxStoreError::Conflict)
            } else {
                Ok(current.revision)
            }
        });
        crate::store::check_guarded_save(guarded, expected_revision, sandbox.revision)?;
        self.sandboxes.insert(id, sandbox);
        Ok(())
    }
}
