verus! {

use crate::agent_access_requests::owner_authority::{decimal_digit, numeral_start, numeral_value};

pub open spec fn stored_reopen_fence_rule(
    stored: StoredFence, result: Result<Option<u64>, InvalidStoredFence>,
) -> bool {
    &&& (result == Ok(None)) <==> (stored is Absent)
    &&& (result is Err) <==> (stored is Other || (stored matches StoredFence::Long(value) && value <= 0))
    &&& result matches Ok(Some(fence)) ==> {
        &&& 1 <= fence <= i64::MAX
        &&& stored == StoredFence::Long(fence as i64)
    }
}

pub open spec fn reopen_envelope_rule(
    receipt: ReceiptEnvelope, parent: ReceiptParent, allowed: bool,
) -> bool {
    allowed <==> {
        &&& receipt.version == 1
        &&& (receipt.sandbox@, receipt.owner@) == (parent.sandbox@, parent.owner@)
        &&& (receipt.revision as int) - (receipt.predecessor as int) == 1
        &&& receipt.revision <= parent.revision
        &&& crate::rules::lower_hex_rule(receipt.key@, true)
        &&& crate::rules::lower_hex_rule(receipt.snapshot@, true)
        &&& crate::rules::lower_hex_rule(receipt.result@, true)
        &&& receipt.accepted_at is Some
        &&& receipt.authorized
    }
}

pub open spec fn reopen_numbered_suffix_rule(
    value: Seq<u8>, prefix: Seq<u8>, offset: Option<usize>,
) -> bool {
    let matching = prefix.len() <= value.len()
        && forall |i: int| 0 <= i < prefix.len() ==> value[i] == prefix[i];
    &&& (offset is None) <==> (!matching
        || forall |i: int| prefix.len() <= i < value.len() ==> value[i] != b':')
    &&& offset matches Some(at) ==> {
        &&& matching
        &&& prefix.len() < at <= value.len()
        &&& value[at - 1] == b':'
        &&& forall |i: int| at <= i < value.len() ==> value[i] != b':'
    }
}

pub open spec fn reopen_numbered_authority_rule(
    operation: &str, canonical: &str, fence: u64, admitted: Option<u64>,
    receipt_revision: u64, parent_revision: u64, lease: Option<ReceiptLease>, allowed: bool,
) -> bool {
    allowed <==> {
        &&& fence > 0
        &&& operation@ == canonical@
        &&& (admitted is None || admitted == Some(fence))
        &&& (lease matches Some(current) && {
            ||| (current.operation@ == operation@ && current.kind is ReviveSandbox && current.origin == fence)
            ||| (current.operation@ != operation@ && receipt_revision < parent_revision
                && current.origin > fence)
        })
    }
}

pub open spec fn reopen_historical_authority_rule(
    history: HistoricalAuthority, admitted: Option<u64>,
    lease: Option<ReceiptLease>, numbered_lease: Option<&str>, allowed: bool,
) -> bool {
    allowed <==> {
        &&& admitted is None
        &&& 1 <= history.generation < history.next_authority
        &&& history.operation@ == history.canonical@
        &&& (history.receipt_revision < history.parent_revision
            || history.generation as int + 1 == history.next_authority as int)
        &&& match lease {
            None => true,
            Some(current) =>
                (numbered_lease is None || numbered_lease.unwrap()@ != current.operation@)
                && (current.operation@ != history.operation@ || current.kind is ReviveSandbox),
        }
    }
}

pub open spec fn reopen_decimal_rule(bytes: Seq<u8>, value: Option<u64>) -> bool {
    let start = numeral_start(bytes, 0);
    let decoded = numeral_value(bytes, start, bytes.len() as int);
    value == if start < bytes.len() && 1 <= decoded <= u64::MAX
        && (forall |i: int| start <= i < bytes.len() ==> decimal_digit(#[trigger] bytes[i]))
    {
        Some(decoded as u64)
    } else {
        None
    }
}


}
