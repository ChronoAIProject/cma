use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn lower_hex_32_rule(bytes: Seq<u8>, valid: bool) -> bool {
    valid == (bytes.len() == 32
        && forall |i: int| 0 <= i < bytes.len() ==> lower_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn revive_receiver_rule(boot: &str, stopped_boot: Option<&str>, payload: &str, named: bool) -> bool {
    named == (lower_hex_32_rule(boot.spec_bytes(), true)
        && crate::rules::lower_hex_rule(payload.spec_bytes(), true)
        && !(stopped_boot is Some && stopped_boot->0@ == boot@))
}

pub open spec fn revive_dispatch_authorized_rule(
    facts: ReviveDispatchFacts, authorized: bool,
) -> bool {
    let executing = facts.kind is ReviveSandbox && facts.phase is Executing
        && facts.status is Reviving
        && facts.operation_sandbox@ == facts.sandbox@;
    let current = facts.generation == facts.newest_generation
        && facts.owner_epoch != 0 && facts.generation != 0;
    let receiver = revive_receiver_rule(facts.boot, facts.stopped_boot, facts.payload, true)
        && facts.retained_runtime is Some && facts.retained_runtime->0@ == facts.runtime@
        && facts.retained_home is Some && facts.retained_home->0@ == facts.home@;
    authorized == (executing && current && receiver)
}

pub open spec fn revive_dispatch_request_rule(
    resource: &OperationResource, operation_sandbox: &str, sandbox: &str, runtime_sandbox: &str,
    generation: u64, observed_generation: u64, allowed: bool,
) -> bool {
    allowed == (resource is Sandbox
        && operation_sandbox@ == sandbox@
        && runtime_sandbox@ == sandbox@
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
