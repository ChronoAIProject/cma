verus! {

pub open spec fn stored_receipt_identity(receipt: StoredReceipt<'_>, parent: StoredParent<'_>) -> bool {
    &&& crate::completeness_contract::text_valid(receipt.producer@)
    &&& crate::completeness_contract::text_valid(receipt.id@)
    &&& crate::completeness_contract::digest_valid(receipt.digest@)
    &&& receipt.owner@ == parent.owner@
    &&& receipt.agent@ == parent.agent@
    &&& parent.turn_sequence == Some(receipt.turn_sequence)
    &&& parent.runtime_generation == Some(receipt.runtime_generation)
    &&& receipt.runtime_generation > 0
}

pub open spec fn certified_units_rule(
    receipt: StoredReceipt<'_>, parent: StoredParent<'_>, result: Option<u64>,
) -> bool {
    let value = cma_platform::budget::valued_units(parent.policy, receipt.input_tokens, receipt.output_tokens);
    let admissible = stored_receipt_identity(receipt, parent) && value <= i64::MAX;
    match result {
        Some(units) => admissible && units == value,
        None => !admissible,
    }
}

}
