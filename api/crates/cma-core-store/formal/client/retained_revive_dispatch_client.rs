use cma_core_store::retained_provider_readback::revive_dispatch_rules::{
    lower_hex_32, revive_dispatch_authorized, revive_dispatch_readback, ReviveDispatchFacts,
};
use vstd::prelude::*;

verus! {
    pub fn a_boot_has_exactly_32_lowercase_digits() {
        let exact = lower_hex_32(&[b'f'; 32]);
        let upper_bytes = [b'F'; 32];
        let ghost upper_first = upper_bytes@[0];
        let upper = lower_hex_32(&upper_bytes);
        let short = lower_hex_32(&[b'f'; 31]);
        let long = lower_hex_32(&[b'f'; 64]);
        assert(upper_first == 70);
        assert(exact && !upper && !short && !long); // checks lower_hex_32_rule with retained_revive_dispatch_client::a_boot_has_exactly_32_lowercase_digits in retained_revive_dispatch::a_boot_has_exactly_32_lowercase_digits
    }

    pub fn a_batch_goes_only_to_a_new_boot_of_the_retained_runtime(facts: &ReviveDispatchFacts<'_>) {
        let accepted = revive_dispatch_authorized(facts);
        let ghost boot = vstd::utf8::encode_utf8(facts.boot@);
        let ghost payload = vstd::utf8::encode_utf8(facts.payload@);
        let ghost requires_current_receiver = facts.sandbox@ == facts.requested_sandbox@
            && facts.generation > 0 && facts.owner_epoch > 0
            && facts.retained_runtime is Some && facts.retained_runtime->0@ == facts.runtime@
            && facts.retained_home is Some && facts.retained_home->0@ == facts.home@
            && (facts.stopped_boot is Some ==> facts.stopped_boot->0@ != facts.boot@)
            && boot.len() == 32 && payload.len() == 64;
        assert(accepted ==> requires_current_receiver); // checks revive_dispatch_authorized_rule with retained_revive_dispatch_client::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime in retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
        assert(facts.phase is FencingRollback ==> !accepted);
        assert(facts.generation != facts.newest_generation ==> !accepted);
    }
    pub fn a_recorded_dispatch_keeps_the_original_image(
        facts: &ReviveDispatchFacts<'_>, stored: Option<&str>, retained: &str,
    ) {
        let read = revive_dispatch_readback(facts, stored, retained);
        let missing = revive_dispatch_readback(facts, None, retained);
        let ghost qualified = stored is Some && stored->0@ == retained@ && facts.generation > 0;
        assert((read ==> qualified) && !missing); // checks revive_dispatch_readback_rule with retained_revive_dispatch_client::a_recorded_dispatch_keeps_the_original_image in retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
    }
}
