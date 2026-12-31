use cma_core_store::agent_log_reader_rules::PreparedActiveProof;
use cma_core_store::agent_log_segments::active_proof::prepare::rules::prepared_leaves;
use vstd::prelude::*;

verus! {

fn prepared_certificate_uses_the_exact_original_leaf_stream() {
    let scanned = [7u8, 8u8];
    let other = [7u8, 9u8];
    let missing = prepared_leaves(None, &scanned);
    let exact = prepared_leaves(Some((true, &scanned)), &scanned);
    let wrong_bytes = prepared_leaves(Some((true, &other)), &scanned);
    let wrong_tag = prepared_leaves(Some((false, &scanned)), &scanned);
    assert(missing is Publish && exact is Retain && wrong_bytes is Conflict && wrong_tag is Conflict); // checks active_certificate_prepared_leaves_rule with prepared_certificate_uses_the_exact_original_leaf_stream in active_certificate_prepare::prepared_certificate_uses_the_exact_original_leaf_stream
}

}
