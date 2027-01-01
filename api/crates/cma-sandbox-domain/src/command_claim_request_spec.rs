use cma_types::resource_access::has_non_whitespace;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn command_claim_request_result(
    holder: &str,
    start: Option<u64>,
    end: Option<u64>,
    result: Result<(), CommandLedgerError>,
) -> bool {
    let valid_holder = encode_utf8(holder@).len() <= 256 && has_non_whitespace(holder@);
    let no_controls = forall|i: int| 0 <= i < holder@.len() ==> {
        let c = (#[trigger] holder@[i]) as u32;
        c >= 32 && (c < 127 || c >= 160)
    };
    let valid_interval = match (start, end) {
        (Some(start), Some(end)) => 1 <= end as int - start as int <= 60,
        _ => false,
    };
    result == if valid_holder && no_controls && valid_interval {
        Ok(())
    } else {
        Err(CommandLedgerError::Invalid)
    }
}

} // verus!
