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
        && facts.status is Reviving && facts.sandbox@ == facts.requested_sandbox@;
    let current = facts.generation == facts.newest_generation
        && facts.owner_epoch != 0 && facts.generation != 0;
    let receiver = lower_hex_32_rule(vstd::utf8::encode_utf8(facts.boot@), true)
        && crate::rules::lower_hex_rule(vstd::utf8::encode_utf8(facts.payload@), true)
        && facts.retained_runtime is Some && facts.retained_runtime->0@ == facts.runtime@
        && !(facts.stopped_boot is Some && facts.stopped_boot->0@ == facts.boot@)
        && facts.retained_home is Some && facts.retained_home->0@ == facts.home@;
    authorized == (executing && current && receiver)
}

pub open spec fn revive_dispatch_readback_rule(
    facts: ReviveDispatchFacts, stored_image: Option<&str>, retained_image: &str, accepted: bool,
) -> bool {
    accepted <==> revive_dispatch_authorized_rule(facts, true)
        && stored_image is Some && stored_image->0@ == retained_image@
}

} // verus!
