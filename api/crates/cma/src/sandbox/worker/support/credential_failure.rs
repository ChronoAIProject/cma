use super::{OwnerReauthorization, WorkerFailure};
use crate::sandbox::credential::CredentialError;

pub(in crate::sandbox::worker) fn credential_failure(error: CredentialError) -> WorkerFailure {
    match error {
        CredentialError::OwnerReauthorization { previous, missing } => {
            let mut failure = WorkerFailure::new(
                "owner_reauthorization_required",
                "verified owner reauthorization is required",
                false,
            );
            failure.reauthorization = Some(Box::new(OwnerReauthorization::Required {
                previous,
                missing,
            }));
            failure
        }
        CredentialError::RetirementAuthorityReplaced(authority) => {
            let mut failure = WorkerFailure::waiting("retirement authority changed");
            failure.reauthorization = Some(Box::new(OwnerReauthorization::Replace(authority)));
            failure
        }
        CredentialError::Uncertain => {
            let mut failure = WorkerFailure::waiting(
                "credential issuance is uncertain; reconciliation will retry",
            );
            failure.credential_issuance_pending = true;
            failure
        }
        CredentialError::ServiceNotGranted(service) => {
            WorkerFailure::service_not_granted(service.as_str())
        }
        CredentialError::Unavailable(_) => {
            WorkerFailure::retryable("credential dependency unavailable")
        }
        CredentialError::Security(_) => {
            WorkerFailure::terminal_security("credential authority was refused")
        }
    }
}
