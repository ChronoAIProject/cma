use vstd::prelude::*;

verus! {

spec fn expected_home_identifier(value: &str) -> bool {
    let text = value@;
    let bytes = vstd::utf8::encode_utf8(text).len();
    let control = exists|i: int| 0 <= i < text.len() && {
        let code = (#[trigger] text[i]) as u32;
        code < 32 || 127 <= code < 160
    };
    0 < bytes <= 256 && !control
        && (text.len() > 0 ==> !text[0].is_whitespace() && !text[text.len() - 1].is_whitespace())
}

pub fn check_home_receipt_fields(
    receipt: cma_sandbox_adapter::HomeReceiptFields<'_>, volume: &str, digest: &str,
) {
    use cma_sandbox_adapter::{home_receipt_fields_match, HomeReceiptFields};
    let ghost fields = receipt;
    let accepted = home_receipt_fields_match(receipt, volume, digest);
    let ghost exact = fields.volume_id@ == volume@ && fields.request_digest@ == digest@
        && expected_home_identifier(fields.storage_reference)
        && expected_home_identifier(fields.storage_generation);
    assert(accepted == exact); // checks home_receipt_fields_rule with check_home_receipt_fields in cleanup_watch::home_receipt_preserves_native_authority_and_refusal_order
    let retained = home_receipt_fields_match(HomeReceiptFields {
        volume_id: "a", request_digest: "a", storage_reference: "a", storage_generation: "a",
    }, "a", "a");
    let replacement = home_receipt_fields_match(HomeReceiptFields {
        volume_id: "a", request_digest: "b", storage_reference: "a", storage_generation: "a",
    }, "a", "a");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@ =~= seq!['a']);
        assert(('a' as u32) == 97);
        assert((97u32 & 127u32) == 97u32) by (bit_vector);
        assert(vstd::utf8::encode_utf8(seq!['a']).len() == 1) by (compute);
    }
    assert(retained && !replacement);
}

pub fn check_home_receipt_authority(native: bool, authority: Option<&u64>) {
    use cma_sandbox_adapter::home_receipt_authority;
    let result = home_receipt_authority(native, authority);
    let ghost exact = match &result {
        Ok(selected) => *selected == authority && native == authority.is_some(),
        Err(refusal) => (refusal is MissingNative && native && authority.is_none())
            || (refusal is UnexpectedNative && !native && authority.is_some()),
    };
    assert(exact); // checks home_receipt_authority_rule with check_home_receipt_authority in cleanup_watch::home_receipt_preserves_native_authority_and_refusal_order
    let pinned = 41u64;
    let retained = home_receipt_authority(true, Some(&pinned));
    let missing = home_receipt_authority::<u64>(true, None);
    let legacy = home_receipt_authority(false, Some(&pinned));
    assert(retained.is_ok() && retained->Ok_0 == Some(&pinned));
    assert(missing.is_err() && missing->Err_0 is MissingNative);
    assert(legacy.is_err() && legacy->Err_0 is UnexpectedNative);
}

}
