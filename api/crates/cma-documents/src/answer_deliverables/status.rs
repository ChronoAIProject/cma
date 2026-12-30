//! Project the actual Answer Deliverable service outcome to its public status.

use super::DeliverableError;
use crate::{
    deliverable_reference::DeliverableStatus,
    deliverable_status::{deliverable_read_status, ObservedDeliverableFailure},
    document_artifacts::DocumentError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        match observed { Err(DeliverableError::File(error)) => file_failure.requires((error,)), _ => true },
        match observed { Err(DeliverableError::Artifact(error)) => artifact_refused.requires((error,)), _ => true },
    ensures deliverable_service_status_result(observed, file_failure, artifact_refused, result)
))]
pub(crate) fn deliverable_service_status<'a, A, R, F, File, Artifact>(
    observed: &'a Result<DeliverableStatus, DeliverableError<A, R, F>>,
    file_failure: File,
    artifact_refused: Artifact,
) -> DeliverableStatus
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
    Artifact: FnOnce(&'a R) -> bool,
{
    match observed {
        Ok(status) => *status,
        Err(DeliverableError::Changed) => DeliverableStatus::Changed,
        Err(DeliverableError::File(error)) => deliverable_read_status(Err(file_failure(error))),
        Err(DeliverableError::Document(DocumentError::NotFound)) => DeliverableStatus::Denied,
        Err(DeliverableError::Artifact(error)) => {
            if artifact_refused(error) {
                DeliverableStatus::Denied
            } else {
                DeliverableStatus::Unavailable
            }
        }
        Err(_) => DeliverableStatus::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliverable_service_classifies_actual_errors() {
        type ServiceResult = Result<DeliverableStatus, DeliverableError<u8, u8, u8>>;
        let unused_file = |_: &u8| panic!("unexpected file classification");
        let unused_artifact = |_: &u8| panic!("unexpected artifact classification");
        let document: ServiceResult = Err(DeliverableError::Document(DocumentError::NotFound));
        let other: ServiceResult = Err(DeliverableError::Document(DocumentError::Unavailable));
        let artifact: ServiceResult = Err(DeliverableError::Artifact(7));
        let file: ServiceResult = Err(DeliverableError::File(9));

        assert_eq!(
            deliverable_service_status(&document, unused_file, unused_artifact),
            DeliverableStatus::Denied,
        );
        assert_eq!(
            deliverable_service_status(&other, unused_file, unused_artifact),
            DeliverableStatus::Unavailable,
        );
        assert_eq!(
            deliverable_service_status(&artifact, unused_file, |&error| error == 7),
            DeliverableStatus::Denied,
        );
        assert_eq!(
            deliverable_service_status(&file, |_| ObservedDeliverableFailure::FileTooLarge, unused_artifact),
            DeliverableStatus::TooLarge,
        );
    }
}
