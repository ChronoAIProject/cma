use crate::sandbox::ProviderRequest;
use cma_types::{seconds_from_rfc3339, ServiceId, SubjectId};

use super::{Sandbox, SandboxEventKind, SandboxModelError, SandboxServiceGrant};

mod rules;
pub use crate::access_services::{scope_service_ids_valid, scope_service_name_valid};
pub use rules::{
    additive_service_name_valid, cold_service_access_settled, live_delivery_authority_matches,
    service_access_request_time_valid, service_access_rotation_required,
    stored_service_grant_header_valid, StoredServiceGrantHeader,
};

pub mod grants;
use grants::{grant_plan, service_grants_valid, GrantHolder, GrantPlan, GrantRequest};
pub mod replay;
use replay::{access_replay_accepted, AccessReceipt};

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: no decision — Check the explicit scope, then the grants.
    pub fn validate_service_access(&self) -> Result<(), SandboxModelError> {
        self.validate_service_scope()?;
        self.validate_service_grants()
    }

    // formal: core — Pass the stored grants and their times with the owner, the initial services and the times of the Sandbox. | sandbox::service_access::grants::service_grants_valid
    fn validate_service_grants(&self) -> Result<(), SandboxModelError> {
        let grants = self.credential.service_grants.as_slice();
        let issued_at = grants
            .iter()
            .map(|grant| seconds_from_rfc3339(&grant.authorized_at))
            .collect::<Vec<_>>();
        let holder = GrantHolder {
            owner: self.owner.as_str(),
            initial: &self.credential.reaches,
            created_at: seconds_from_rfc3339(&self.created_at),
            updated_at: seconds_from_rfc3339(&self.updated_at),
            key_generation: self.credential.key_generation,
        };
        service_grants_valid(grants, &issued_at, holder)
            .then_some(())
            .ok_or_else(invalid_access)
    }

    /// Admission changes authority only between runtimes, never during owner work.
    // formal: core — Pass the request and the state of the Sandbox, then store the planned grant in a checked copy. | sandbox::service_access::grants::grant_plan
    pub fn grant_service_access(
        &mut self,
        owner: &SubjectId,
        services: &[ServiceId],
        at: String,
    ) -> Result<Option<SandboxServiceGrant>, SandboxModelError> {
        self.validate()?;
        let plan = grant_plan(&GrantRequest {
            caller: owner.as_str(),
            owner: self.owner.as_str(),
            managed: self.credential.source.is_managed(),
            services,
            held: &self.credential.effective_reaches(),
            settled: self.service_access_is_settled(),
            scoped: self.credential.service_scope.is_some(),
            requested_at: seconds_from_rfc3339(&at),
            updated_at: seconds_from_rfc3339(&self.updated_at),
            key_generation: self.credential.key_generation,
            sandbox_revision: self.revision,
        })
        .ok_or_else(invalid_access)?;
        let GrantPlan::Add {
            services,
            credential_generation_floor,
            sandbox_revision,
        } = plan
        else {
            return Ok(None);
        };
        let grant = SandboxServiceGrant {
            services,
            authorized_by: owner.clone(),
            authorized_at: at.clone(),
            credential_generation_floor,
        };
        let mut next = self.clone();
        next.credential.service_grants.push(grant.clone());
        // Skip material an expired pre-grant worker might still mint in custody.
        next.credential.key_generation = credential_generation_floor;
        next.updated_at = at;
        next.revision = sandbox_revision;
        next.validate()?;
        *self = next;
        Ok(Some(grant))
    }

    // formal: core — Pass the original credential states and return the existing typed access refusal. | credential::service_access_successor::service_access_successor_allowed
    pub fn validate_service_access_successor(&self, next: &Self) -> Result<(), SandboxModelError> {
        if crate::credential::service_access_successor_allowed(&self.credential, &next.credential) {
            Ok(())
        } else {
            Err(invalid_access())
        }
    }

    // formal: core — Pass status and presence of the three original barriers. | sandbox::service_access::rules::cold_service_access_settled
    pub fn service_access_is_settled(&self) -> bool {
        cold_service_access_settled(
            self.status,
            self.runtime.is_some(),
            self.lifecycle.checkpoint_capture.is_some(),
            self.credential.pending.is_some(),
        )
    }

    // formal: core — Replay an access event on a copy and pass both receipts with the comparison of both records. Every other event keeps the unchanged successor check. | sandbox::service_access::replay::access_replay_accepted
    pub fn validate_service_access_transaction(
        &self,
        next: &Self,
        event: &SandboxEventKind,
        at: &str,
    ) -> Result<(), SandboxModelError> {
        let accepted = match event {
            SandboxEventKind::ServiceAccessRevised { scope } => {
                let mut expected = self.clone();
                let actual = expected.revise_live_service_access_with_connection(
                    &scope.authorized_by,
                    &scope.services,
                    scope.connection.clone(),
                    at.into(),
                )?;
                access_replay_accepted(
                    AccessReceipt::Revised {
                        actual: &actual,
                        stored: scope,
                    },
                    expected.same_record(next),
                )
            }
            SandboxEventKind::ServiceAccessGranted { grant } => {
                let mut expected = self.clone();
                let actual = expected.grant_service_access(
                    &grant.authorized_by,
                    &grant.services,
                    at.into(),
                )?;
                access_replay_accepted(
                    AccessReceipt::Granted {
                        actual: actual.as_ref(),
                        stored: grant,
                    },
                    expected.same_record(next),
                )
            }
            _ => return self.validate_service_access_successor(next),
        };
        accepted.then_some(()).ok_or_else(invalid_access)
    }

    // formal: blocked — Compare every field of two whole Sandboxes. | Derived PartialEq of the generic Sandbox | The verifier has no contract for the derived equality of the whole record. access_replay_accepted decides what its answer means. | service_access_replay::a_replayed_event_gives_the_exact_record_and_receipt
    fn same_record(&self, other: &Self) -> bool {
        self == other
    }
}

// formal: no decision — Construct the fixed field error.
fn invalid_access() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.service_access")
}
