use vstd::string::StringSliceAdditionalSpecFns;
use cma_runtime_wire::provider_finality::provider_finality_digest_rule;

verus! {

pub open spec fn retained_ready_text_rule(length: Option<usize>, result: bool) -> bool {
    result <==> length is Some && length->Some_0 <= 4096
}

pub open spec fn retained_ready_evidence_rule(
    stream: u128, expected: Option<u128>, acknowledged: u64, first: u64, observed: u64,
    digest: Option<&str>, result: bool,
) -> bool {
    result <==> stream != 0 && (expected is None || expected == Some(stream))
        && acknowledged as int + 1 == first as int && acknowledged <= observed
        && if acknowledged == 0 { digest is None }
           else { digest is Some && provider_finality_digest_rule(digest->Some_0.spec_bytes()) }
}

pub open spec fn retained_ready_cursor_rule(confirmed: u128, observed: Option<u128>, first: u64, result: Option<u64>) -> bool {
    match result {
        Some(cursor) => observed == Some(confirmed) && cursor as int + 1 == first as int,
        None => observed != Some(confirmed) || first == 0,
    }
}

pub open spec fn pinned_ready_stream_rule(held: u128, reported: u128, result: bool) -> bool {
    result <==> held == reported
}

}
