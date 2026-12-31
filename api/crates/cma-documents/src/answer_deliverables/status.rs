//! Classify observed Answer Deliverable outcomes for status and file reads.

use super::{DeliverableError, DeliverableRuntimeRefusal};
use crate::{
    deliverable_path_policy::deliverable_fallback,
    deliverable_read_target::deliverable_receipt_path_agrees,
    deliverable_reference::DeliverableStatus,
    deliverable_status::{deliverable_read_status, ObservedDeliverableFailure},
    document_artifacts::DocumentError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("status_spec.rs");

/// A caller can read a resource only through the configured port.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_read_port_result(port, result)))]
pub(crate) fn deliverable_read_port<T, A, R, F>(
    port: Option<T>,
) -> Result<T, DeliverableError<A, R, F>> {
    port.ok_or(DeliverableError::Unavailable)
}

/// A file reader must return a receipt for the exact requested path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_file_target_result(requested, received, result)))]
pub(crate) fn deliverable_file_target<A, R, F>(
    requested: &str,
    received: &str,
) -> Result<(), DeliverableError<A, R, F>> {
    if deliverable_receipt_path_agrees(requested, received) {
        Ok(())
    } else {
        Err(DeliverableError::Invalid)
    }
}

/// Preserve the runtime refusal when it reaches the deliverable service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_runtime_refusal_result(refusal, result)))]
pub(crate) fn deliverable_runtime_refusal<A, R, F>(
    refusal: DeliverableRuntimeRefusal,
) -> DeliverableError<A, R, F> {
    match refusal {
        DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable,
        DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound,
    }
}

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

/// Only a missing relative file can retry inside the worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match first { Err(DeliverableError::File(error)) => classify.requires((error,)), _ => true },
    ensures runtime_file_fallback_result(first, relative@, prefix, classify, result)
))]
pub(crate) fn runtime_file_fallback<'a, T, A, R, F, File>(
    first: &'a Result<T, DeliverableError<A, R, F>>,
    relative: &[u8],
    prefix: &[u8],
    classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match first {
        Err(DeliverableError::File(error)) => {
            let missing = matches!(classify(error), ObservedDeliverableFailure::FileMissing);
            deliverable_fallback(relative, Some(prefix), missing)
        }
        _ => false,
    }
}

/// A bounded read reports changed content when the file outgrows its retained size.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires match observed { DeliverableError::File(error) => classify.requires((error,)), _ => true },
    ensures retained_file_read_changed_result(observed, classify, result)
))]
pub(crate) fn retained_file_read_changed<'a, A, R, F, File>(
    observed: &'a DeliverableError<A, R, F>,
    classify: File,
) -> bool
where
    File: FnOnce(&'a F) -> ObservedDeliverableFailure,
{
    match observed {
        DeliverableError::File(error) => {
            matches!(classify(error), ObservedDeliverableFailure::FileTooLarge)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliverable_reads_require_the_original_port_and_path() {
        assert!(matches!(
            deliverable_read_port::<_, u8, u8, u8>(Some(17)),
            Ok(17)
        ));
        assert!(matches!(
            deliverable_read_port::<u8, u8, u8, u8>(None),
            Err(DeliverableError::Unavailable)
        ));
        for received in ["report", "other/report.md", "report.MD", "report.md/old"] {
            assert!(matches!(
                deliverable_file_target::<u8, u8, u8>("report.md", received),
                Err(DeliverableError::Invalid)
            ));
        }
        assert!(matches!(
            deliverable_file_target::<u8, u8, u8>("report.md", "report.md"),
            Ok(())
        ));
    }

    #[test]
    fn deliverable_runtime_refusals_keep_their_public_result() {
        assert!(matches!(
            deliverable_runtime_refusal::<u8, u8, u8>(DeliverableRuntimeRefusal::NotFound),
            DeliverableError::NotFound
        ));
        assert!(matches!(
            deliverable_runtime_refusal::<u8, u8, u8>(DeliverableRuntimeRefusal::Unavailable),
            DeliverableError::Unavailable
        ));
    }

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

    #[test]
    fn deliverable_runtime_retries_only_a_missing_unprefixed_file() {
        type ReadResult = Result<(), DeliverableError<u8, u8, ObservedDeliverableFailure>>;
        let missing: ReadResult =
            Err(DeliverableError::File(ObservedDeliverableFailure::FileMissing));
        let denied: ReadResult =
            Err(DeliverableError::File(ObservedDeliverableFailure::FileAccessRefused));
        let absent_document: ReadResult = Err(DeliverableError::Document(DocumentError::NotFound));
        let success: ReadResult = Ok(());
        let classify = |error: &ObservedDeliverableFailure| *error;
        let unused_file = |_: &ObservedDeliverableFailure| panic!("expected no file classification");

        assert!(runtime_file_fallback(&missing, b"out.csv", b"cma/wt", classify));
        assert!(!runtime_file_fallback(&missing, b"cma/wt/out.csv", b"cma/wt", classify));
        assert!(!runtime_file_fallback(&denied, b"out.csv", b"cma/wt", classify));
        assert!(!runtime_file_fallback(&absent_document, b"out.csv", b"cma/wt", unused_file));
        assert!(!runtime_file_fallback(&success, b"out.csv", b"cma/wt", unused_file));
    }

    #[test]
    fn deliverable_retained_read_only_maps_a_file_size_refusal_to_changed() {
        type ReadError = DeliverableError<u8, u8, ObservedDeliverableFailure>;
        let size: ReadError = DeliverableError::File(ObservedDeliverableFailure::FileTooLarge);
        let missing: ReadError = DeliverableError::File(ObservedDeliverableFailure::FileMissing);
        let no_port: ReadError = DeliverableError::Unavailable;
        let classify = |error: &ObservedDeliverableFailure| *error;

        assert!(retained_file_read_changed(&size, classify));
        assert!(!retained_file_read_changed(&missing, classify));
        assert!(!retained_file_read_changed(&no_port, |_| panic!("expected no file classification")));
    }
}
