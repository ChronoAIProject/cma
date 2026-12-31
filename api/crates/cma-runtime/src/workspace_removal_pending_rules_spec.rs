use crate::enforcement::same_bytes;
use vstd::prelude::*;

verus! {
    pub open spec fn pending_removal_inventory_rule(
        request_count: usize, listed: Seq<&[u8]>, admitted: Seq<&[u8]>, result: bool,
    ) -> bool {
        result <==> request_count == listed.len() && listed.len() == admitted.len()
            && (forall |i: int| 0 <= i < listed.len() ==> same_bytes(#[trigger] listed[i]@, admitted[i]@))
    }

    pub open spec fn pending_removal_receipt_rule<S>(receipt: Seq<u8>, expected: Seq<u8>, live: u32, slot: S, result: Result<S, ()>) -> bool {
        let confirmed = same_bytes(receipt, expected) && live == 0;
        &&& (result == Ok(slot) <==> confirmed)
        &&& (result.is_err() <==> !confirmed)
    }

    pub open spec fn pending_removal_confirm_rule<S>(removed: Option<S>, result: Result<S, ()>) -> bool {
        &&& (result.is_err() <==> removed.is_none())
        &&& (result.is_ok() ==> removed == Some(result.unwrap()))
    }

    pub open spec fn pending_removal_publish_rule<R>(remaining: usize, request: R, result: Result<R, ()>) -> bool {
        &&& (result == Ok(request) <==> remaining == 0)
        &&& (result.is_err() <==> remaining > 0)
    }
}
