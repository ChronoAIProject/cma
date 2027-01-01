verus! {

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn lower_hex_32_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid == (bytes.len() == 32
        && forall |i: int| 0 <= i < bytes.len() ==> lower_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn revive_dispatch_authorized_rule(
    facts: ReviveDispatchFacts, authorized: bool,
) -> bool {
    let executing = facts.kind is ReviveSandbox && facts.phase is Executing
        && facts.status is Reviving && facts.same_sandbox;
    let current = facts.generation == facts.newest_generation
        && facts.owner_epoch != 0 && facts.generation != 0;
    let receiver = facts.boot_is_exact && facts.payload_is_exact
        && facts.retained_runtime is Some && facts.retained_runtime->0@ == facts.runtime@
        && !(facts.stopped_boot is Some && facts.stopped_boot->0@ == facts.boot@)
        && facts.retained_home is Some && facts.retained_home->0@ == facts.home@;
    authorized == (executing && current && receiver)
}

pub open spec fn revive_dispatch_request_rule(
    sandbox_operation: bool, operation_names_sandbox: bool, runtime_names_sandbox: bool,
    generation: u64, observed_generation: u64, allowed: bool,
) -> bool {
    allowed == (sandbox_operation && operation_names_sandbox && runtime_names_sandbox
        && generation == observed_generation)
}

pub open spec fn stored_dispatch_rule(
    existing_is_same: Option<bool>, stored: StoredDispatch,
) -> bool {
    &&& (stored is Record) == (existing_is_same is None)
    &&& (stored is Recorded) == (existing_is_same == Some(true))
}

pub open spec fn dispatched_pair_rule<D, P>(
    dispatch: Option<D>, permit: Option<P>, pair: Option<(D, P)>,
) -> bool {
    match pair {
        Some((sent, permitted)) => dispatch == Some(sent) && permit == Some(permitted),
        None => dispatch is None || permit is None,
    }
}

pub open spec fn retained_dispatch_rule(
    facts: ReviveDispatchFacts, stored_image: Option<&str>, image: &str, retained: bool,
) -> bool {
    retained == (revive_dispatch_authorized_rule(facts, true) && crate::rules::retained_text_rule(stored_image, image, Ok(())))
}

} // verus!
