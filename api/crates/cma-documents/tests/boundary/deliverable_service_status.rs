use cma_documents::{answer_deliverables::{status::*, DeliverableError, DeliverableRuntimeRefusal}, deliverable_reference::DeliverableStatus, deliverable_status::ObservedDeliverableFailure, document_artifacts::DocumentError};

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
