use cma_kit_mongo::read_consumption::ReadConsumption;

verus! {

pub fn check_read_document(documents: u64, bytes: u64, completed: bool, encoded_bytes: u64) {
    let mut general = ReadConsumption { documents, bytes, completed };
    general.document(encoded_bytes);
    assert(general.documents >= documents && general.bytes >= bytes && general.completed == completed);
    let mut normal = ReadConsumption { documents: 3, bytes: 12, completed: false };
    normal.document(8);
    let mut saturated = ReadConsumption { documents: u64::MAX, bytes: u64::MAX - 1, completed: true };
    saturated.document(8);
    assert(normal.documents == 4 && normal.bytes == 20 && !normal.completed && saturated.documents == u64::MAX && saturated.bytes == u64::MAX && saturated.completed); // checks read_document_rule as read-document with check_read_document in read_consumption::read_consumption_counts_partial_successful_and_saturated_reads
}

pub fn check_read_complete(documents: u64, bytes: u64, completed: bool) {
    let mut general = ReadConsumption { documents, bytes, completed };
    general.complete();
    assert(general.completed && general.documents == documents && general.bytes >= bytes);
    let mut partial = ReadConsumption { documents: 3, bytes: 20, completed: false };
    partial.complete();
    assert(partial.completed && partial.documents == 3 && partial.bytes == 20); // checks read_complete_rule as read-complete with check_read_complete in read_consumption::read_consumption_counts_partial_successful_and_saturated_reads
}

pub fn check_read_deltas(documents: u64, bytes: u64, completed: bool) {
    let general = ReadConsumption { documents, bytes, completed };
    let actual = general.deltas();
    assert(actual.operations == 1 && actual.documents == documents && actual.bytes == bytes);
    let partial = ReadConsumption { documents: 3, bytes: 20, completed: false }.deltas();
    let finished = ReadConsumption { documents: 2, bytes: 15, completed: true }.deltas();
    assert(partial.operations == 1 && partial.failures == 1 && partial.documents == 3 && partial.bytes == 20 && finished.operations == 1 && finished.failures == 0 && finished.documents == 2 && finished.bytes == 15); // checks read_deltas_rule as read-deltas with check_read_deltas in read_consumption::read_consumption_counts_partial_successful_and_saturated_reads
}

} // verus!
