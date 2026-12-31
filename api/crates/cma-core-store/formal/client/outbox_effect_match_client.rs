use cma_core_store::outbox_effect_match::*;
use vstd::prelude::*;

verus! {

pub fn check_effect_field_rule() {
    let absent = effect_field::<u64>(None);
    assert(absent is Missing);
    let original = 17u64;
    let stored = effect_field(Some(&original));
    assert(stored matches EffectField::Literal(value) && *value == 17); // checks effect_field_rule with outbox_effect_match_client::check_effect_field_rule in outbox_effect_match::outbox_effect_match_preserves_literal_and_roster
}

}
