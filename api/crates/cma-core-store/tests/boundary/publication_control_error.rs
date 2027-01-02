use cma_core_store::control_publication_error::control_store::*;
use cma_core_store::control_publication_error::rules::{Publication, StorageFailure};

#[test]
fn keeps_exact_control_and_storage_failures() {
    let decide = publication_control_error::<u8, u8, u8>;
    assert_eq!(
        decide(Publication::LegacyTurnUnsettled),
        PublicationControlError::TurnUnsettled,
    );
    assert_eq!(
        decide(Publication::Log(StorageFailure::Capacity)),
        PublicationControlError::TurnUnsettled,
    );
    assert_eq!(
        decide(Publication::LegacyConflict),
        PublicationControlError::Conflict
    );
    assert_eq!(
        decide(Publication::Log(StorageFailure::Domain(
            PublicationStoreError::Missing
        ))),
        PublicationControlError::Missing,
    );
    assert_eq!(
        decide(Publication::Log(StorageFailure::Domain(
            PublicationStoreError::Corrupt(7)
        ))),
        PublicationControlError::Corrupt(7),
    );
    assert_eq!(
        decide(Publication::Log(StorageFailure::Domain(
            PublicationStoreError::Other(9)
        ))),
        PublicationControlError::Unavailable(9),
    );
    assert_eq!(
        decide(Publication::Log(StorageFailure::Driver(5))),
        PublicationControlError::Driver(5),
    );
}
