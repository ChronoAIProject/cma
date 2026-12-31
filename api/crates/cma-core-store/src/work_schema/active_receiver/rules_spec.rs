verus! {

pub open spec fn row_shard_rule(stored: Option<i64>, expected: u16, current: bool) -> bool {
    current <==> (stored matches Some(value) && value as int == expected as int)
}

pub open spec fn stored_epoch_rule(stored: StoredEpoch, epoch: ObservedEpoch) -> bool {
    &&& (epoch is Malformed <==> stored is Malformed)
    &&& (epoch is Negative <==> (stored matches StoredEpoch::Integer(value) && value <= -1))
    &&& (stored is Absent ==> epoch == ObservedEpoch::Known(0))
    &&& (stored matches StoredEpoch::Integer(value) ==> value >= 0 ==>
        (epoch matches ObservedEpoch::Known(known) && known as int == value as int))
}

pub open spec fn runtime_is_started(runtime: ReceiverRuntime<'_>) -> bool {
    &&& runtime.runtime@.len() > 0
    &&& (runtime.generation matches Some(generation) && generation as int >= 1)
    &&& (runtime.boot matches Some(boot) && boot@.len() > 0)
}

pub open spec fn receiver_generation_rule(evidence: ReceiverEvidence<'_>, generation: Option<u64>) -> bool {
    &&& (generation is Some <==> {
        &&& evidence.status is Active
        &&& evidence.shard_is_owned
        &&& evidence.current_protocol == evidence.protocol
        &&& evidence.member@.len() > 0
        &&& (evidence.runtime matches Some(runtime) && runtime_is_started(runtime))
    })
    &&& (generation is Some ==> (evidence.runtime matches Some(runtime) && runtime.generation == generation))
}

pub open spec fn receiver_fence_rule(operation: Option<u64>, unnumbered: u64, fence: u64) -> bool {
    &&& (operation is Some ==> operation == Some(fence))
    &&& (operation is None ==> fence == unnumbered)
}

pub open spec fn due_delivery_rule(purpose: ActiveReceiverPurpose, bound: bool) -> bool {
    bound <==> purpose is CredentialDelivery
}

pub open spec fn grant_is_fresh_rule(expires_at_ms: i64, server_now_ms: i64, term_ms: i64, fresh: bool) -> bool {
    term_ms >= 0 ==> (fresh <==> expires_at_ms as int >= server_now_ms as int + term_ms as int / 2 + 1)
}

pub open spec fn next_epoch_rule(observed: u64, next: Option<u64>) -> bool {
    &&& (next is None <==> observed == u64::MAX)
    &&& (next matches Some(epoch) ==> epoch as int == observed as int + 1)
}

}
