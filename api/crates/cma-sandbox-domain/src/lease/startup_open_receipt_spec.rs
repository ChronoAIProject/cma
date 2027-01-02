use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn startup_open_digest_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn startup_open_receipt_step_result(
    receipt: StartupOpenReceipt<'_>, time: Option<Option<u64>>, key: Option<&str>,
    result: StartupOpenReceiptStep,
) -> bool {
    let digest = receipt.digest.spec_bytes();
    let origin = receipt.authority_fence >= receipt.originating_fence && receipt.runtime_generation > 0;
    let canonical = digest.len() == 64
        && forall |i: int| 0 <= i < digest.len() ==> startup_open_digest_byte(#[trigger] digest[i]);
    let named = receipt.originating_fence > 0
        && cma_types::resource_access::has_non_whitespace(receipt.operation@)
        && cma_types::resource_access::has_non_whitespace(receipt.conversation@);
    if !origin || !canonical {
        result is Refused
    } else {
        match time {
            None => result is ReadTime,
            Some(None) => result is Refused,
            Some(Some(_)) if !named => result is Refused,
            Some(Some(_)) => match key {
                None => result is ReadKey,
                Some(expected) => (result is Accepted && receipt.effect_key@ == expected@)
                    || (result is Refused && receipt.effect_key@ != expected@),
            },
        }
    }
}

}
