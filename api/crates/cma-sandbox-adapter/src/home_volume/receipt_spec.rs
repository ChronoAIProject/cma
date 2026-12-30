use cma_runtime_wire::home_volume::volume_identifier_rule;

verus! {

pub open spec fn home_receipt_fields_rule(
    receipt: HomeReceiptFields<'_>, volume_id: &str, request_digest: &str, accepted: bool,
) -> bool {
    let allocation = receipt.volume_id@ == volume_id@;
    let digest = receipt.request_digest@ == request_digest@;
    let storage = volume_identifier_rule(receipt.storage_reference)
        && volume_identifier_rule(receipt.storage_generation);
    &&& allocation && digest && storage ==> accepted
    &&& accepted ==> allocation && digest && storage
}

pub open spec fn home_receipt_authority_rule<T>(
    native: bool, authority: Option<&T>, result: Result<Option<&T>, HomeAuthorityRefusal>,
) -> bool {
    let admitted = native == authority.is_some();
    &&& result.is_ok() == admitted
    &&& admitted ==> result->Ok_0 == authority
    &&& !admitted && native ==> result->Err_0 is MissingNative
    &&& !admitted && !native ==> result->Err_0 is UnexpectedNative
}

}
