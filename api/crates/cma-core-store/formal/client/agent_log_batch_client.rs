use cma_core_store::agent_log_storage::scan::rules::{batch_row, BatchRefusal};
use vstd::prelude::*;

verus! {

pub fn only_a_document_item_reaches_the_stored_row_checks() {
    let document = batch_row::<u64, u8>(Ok(Some(7)));
    let other = batch_row::<u64, u8>(Ok(None));
    let undecodable = batch_row::<u64, u8>(Err(3));
    let ghost exact = document == Ok::<u64, BatchRefusal<u8>>(7)
        && other == Err::<u64, BatchRefusal<u8>>(BatchRefusal::NotADocument)
        && undecodable == Err::<u64, BatchRefusal<u8>>(BatchRefusal::Undecodable(3u8));
    assert(exact); // checks legacy_scan_batch_row with agent_log_batch_client::only_a_document_item_reaches_the_stored_row_checks in agent_log_strand_c::cursor_batch_items_keep_the_driver_boundary
}

}
