use crate::diagnostics::rules::cap_counter;

verus! {

pub open spec fn read_document_rule(
    before: ReadConsumption, after: ReadConsumption, encoded_bytes: u64,
) -> bool {
    &&& after.documents as int == cap_counter(before.documents as int + 1)
    &&& after.bytes as int == cap_counter(before.bytes as int + encoded_bytes as int)
    &&& after.completed == before.completed
}

pub open spec fn read_complete_rule(before: ReadConsumption, after: ReadConsumption) -> bool {
    &&& after.completed
    &&& after.documents == before.documents
    &&& after.bytes == before.bytes
}

pub open spec fn read_deltas_rule(consumed: ReadConsumption, result: ReadDeltas) -> bool {
    &&& result.operations == 1
    &&& result.failures <= 1
    &&& (result.failures == 0 <==> consumed.completed)
    &&& result.documents == consumed.documents
    &&& result.bytes == consumed.bytes
}

} // verus!
