use cma_sandbox_adapter::hosted_acp_ingress_components::{
    conversation_pool_storage_bytes, covers_conversation_pool_storage,
};
use vstd::prelude::*;

verus! {

fn check_conversation_pool_storage(pool_bytes: usize) {
    let maximum = conversation_pool_storage_bytes(715_827_882);
    assert(maximum == Some(4_294_967_292)); // checks conversation_pool_storage_rule with check_conversation_pool_storage in hosted_ingress_components::conversation_pool_total_keeps_the_exact_plan_bound
    let beyond = conversation_pool_storage_bytes(715_827_883);
    assert(beyond is None);
    let six = conversation_pool_storage_bytes(1);
    assert(six == Some(6));

    let result = conversation_pool_storage_bytes(pool_bytes);
    assert(match result {
        Some(bytes) => bytes as int == 6 * (pool_bytes as int) && bytes <= 4_294_967_295usize,
        None => 6 * (pool_bytes as int) > 4_294_967_295usize as int,
    });
}

fn check_conversation_pool_allowance(available: usize, required: usize) {
    let exact = covers_conversation_pool_storage(64, 64);
    assert(exact); // checks conversation_pool_allowance_rule with check_conversation_pool_allowance in hosted_ingress_components::conversation_pool_allowance_includes_exact_equality
    let short = covers_conversation_pool_storage(63, 64);
    assert(!short);
    let excess = covers_conversation_pool_storage(65, 64);
    assert(excess);

    let covered = covers_conversation_pool_storage(available, required);
    assert(covered ==> required <= available);
    assert(!covered ==> available < required);
}

}
