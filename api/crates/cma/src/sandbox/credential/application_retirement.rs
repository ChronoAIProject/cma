//! The application path for managed keys, entered after the owner attempt.
use super::*;
use cma_auth::access_retirement::{retirement, Action, Observation, OwnerAttempt, Recovery, Scope};

impl ManagedSandboxCredentials {
    // Order before DELETE: the_application_only_ends_displaced_managed_keys_after_owner_absence.
    // formal: blocked — Read custody and owner access before checking the claim around DELETE. | async, MongoDB and HTTP | Decided by access_retirement::retirement. | displaced_debt_rechecks_the_claim_after_delete
    pub(in crate::sandbox::credential) async fn end_retired_key(
        &self,
        sandbox: &Sandbox,
        id: &str,
        approval_needed: bool,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<bool, CredentialError> {
        let owner = OwnerAttempt::Managed { approval_needed };
        match retirement(Observation::Begin {
            owner,
            configured: self.issuer.has_retirement_client(),
        }) {
            Action::Locate => {}
            Action::Keep => return Ok(false),
            _ => return Err(CredentialError::RenewalAuthorityUnavailable),
        }
        let keys = &sandbox.credential;
        let recovery = Recovery {
            retiring: sandbox.status == layer2_core::sandbox::SandboxStatus::Retiring,
            owns_work: sandbox.in_flight_operation().is_some(),
            managed: keys.source.is_managed(),
        };
        let (displaced, named) = match retirement(Observation::Locate {
            id,
            current: keys.current.iter().any(|key| key.provider_key_id == id),
            pending: keys.pending.iter().any(|key| key.provider_key_id == id),
            debt: keys
                .revoke_debt
                .iter()
                .any(|debt| debt.provider_key_id == id),
            recovery,
        }) {
            Action::Located { displaced, named } => (displaced, named),
            Action::InspectCustody => (false, self.proves_retirement_key(sandbox, id).await?),
            _ => return Err(CredentialError::RenewalAuthorityUnavailable),
        };
        let intent = self
            .custody
            .issuance(sandbox)
            .await
            .map_err(custody_error)?;
        let issuance = intent.as_ref().map(|intent| match &intent.identity {
            IssuanceIdentity::Prepared {
                provider_identity, ..
            } => Some(Scope {
                owner: intent.owner.as_str(),
                sandbox: intent.sandbox_id.as_str(),
                issuer: provider_identity,
            }),
            IssuanceIdentity::LegacyUnobserved => None,
        });
        let issuer = self.issuer.provider_identity();
        let access = self.tokens.retirement_access(&sandbox.owner).await;
        match retirement(Observation::Managed {
            owner,
            expected: Scope {
                owner: sandbox.owner.as_str(),
                sandbox: sandbox.id.as_str(),
                issuer: &issuer,
            },
            issuance,
            recovery,
            displaced,
            named,
            access,
            claim: current(),
        }) {
            Action::EndKey => {}
            Action::Keep => return Ok(false),
            _ => return Err(CredentialError::RenewalAuthorityUnavailable),
        }
        let ended = self.issuer.end_client_key(id).await;
        match retirement(Observation::AfterDelete {
            claim: current(),
            ended,
        }) {
            Action::Settle => Ok(true),
            Action::Keep => Ok(false),
            _ => Err(CredentialError::RenewalAuthorityUnavailable),
        }
    }
}
