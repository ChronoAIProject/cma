use cma_documents::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_deletion_obligation_fields(prior: TombstoneSnapshot, activation: DeletionActivation)
    requires
        checked_activation_result(
            activation.version, activation.kind, activation.phase, activation.inventory_sha256,
            activation.activation_id, activation.baseline_rows, activation.next_row, true,
        ),
{
    let result = deletion_obligation_fields(prior, activation);
    assert(result is Ok // checks deletion_obligation_fields_result with live_deletion_client::check_deletion_obligation_fields in deletion_obligation_fields_boundary
        && result->Ok_0.version == 1
        && result->Ok_0.kind@ == "deletion"@
        && result->Ok_0.document_id@ == prior.id@
        && result->Ok_0.owner_hash@ == prior.owner_hash@
        && result->Ok_0.request_hash@ == prior.request_hash@
        && result->Ok_0.revision == prior.deleted_revision
        && result->Ok_0.deleted_at@ == prior.deleted_at@
        && result->Ok_0.activation_id@ == activation.activation_id->Some_0@
        && result->Ok_0.inventory_sha256@ == activation.inventory_sha256->Some_0@);
}

pub fn check_deletion_owner_lookup(record: u64) {
    let present = deletion_owner_lookup(Ok(record));
    let vanished = deletion_owner_lookup::<u64>(Err(DocumentError::NotFound));
    let unavailable = deletion_owner_lookup::<u64>(Err(DocumentError::Unavailable));
    assert(present == Ok(Some(record)) && vanished == Ok(None) && unavailable == Err(DocumentError::Unavailable)); // checks deletion_owner_lookup_result with live_deletion_client::check_deletion_owner_lookup in deletion_owner_readback_boundary
}

pub fn check_deletion_owner_readback(receipt: u64) {
    let found = deletion_owner_readback(Ok(Some(receipt)));
    let missing = deletion_owner_readback::<u64>(Ok(None));
    let corrupt = deletion_owner_readback::<u64>(Err(DocumentError::Corrupt));
    assert(found == Ok(receipt) && missing == Err(DocumentError::NotFound) && corrupt == Err(DocumentError::Corrupt)); // checks deletion_owner_readback_result with live_deletion_client::check_deletion_owner_readback in deletion_owner_readback_boundary
}

}
