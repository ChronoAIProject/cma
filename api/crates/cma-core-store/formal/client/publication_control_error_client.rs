use cma_core_store::control_publication_error::control_store::*;
use cma_core_store::control_publication_error::rules::{Publication, StorageFailure};
use vstd::prelude::*;

verus! {

fn keeps_storage_and_control_refusals_distinct() {
    let capacity = publication_control_error::<u8, u8, u8>(Publication::Log(StorageFailure::Capacity));
    let conflict = publication_control_error::<u8, u8, u8>(Publication::LegacyConflict);
    let absent = publication_control_error::<u8, u8, u8>(Publication::Log(
        StorageFailure::Domain(PublicationStoreError::Missing)));
    let corrupt = publication_control_error::<u8, u8, u8>(Publication::Log(
        StorageFailure::Domain(PublicationStoreError::Corrupt(7))));
    let unavailable = publication_control_error::<u8, u8, u8>(Publication::Log(
        StorageFailure::Domain(PublicationStoreError::Other(9))));
    let driver = publication_control_error::<u8, u8, u8>(Publication::Log(StorageFailure::Driver(5)));
    assert(capacity is TurnUnsettled && conflict is Conflict && absent is Missing);
    assert(corrupt == PublicationControlError::Corrupt(7) && driver == PublicationControlError::Driver(5));
    assert(unavailable == PublicationControlError::Unavailable(9)); // checks publication_control_error_result with publication_control_error_client::keeps_storage_and_control_refusals_distinct in publication_control_error::keeps_exact_control_and_storage_failures
}

}
