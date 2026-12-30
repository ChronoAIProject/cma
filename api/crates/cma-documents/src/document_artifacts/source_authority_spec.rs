verus! {
pub closed spec fn fence_parts(fence: &DocumentSourceFence) -> (u64, String) {
    (fence.generation, fence.reservation_id)
}
pub open spec fn fence_construction_result(generation: u64, reservation: String, result: Result<DocumentSourceFence, DocumentError>) -> bool {
    match result {
        Ok(fence) => crate::rules::source_fence_result(generation, reservation, Ok(fence_parts(&fence))),
        Err(error) => crate::rules::source_fence_result(generation, reservation, Err(error)),
    }
}
pub open spec fn fence_generation_result(fence: &DocumentSourceFence, result: u64) -> bool {
    result == fence_parts(fence).0
}
pub open spec fn fence_reservation_result(fence: &DocumentSourceFence, result: &str) -> bool {
    result@ == fence_parts(fence).1@
}
pub open spec fn source_write_result(write: &DocumentSourceWrite, result: u64) -> bool {
    result == if write.fence is Some { fence_parts(&write.fence->Some_0).0 } else { 1 }
}
}
