use cma_auth::rules::guild_share_assertion_eligible;
use vstd::prelude::*;

verus! {

pub fn check_guild_share_assertion(person: bool, checked: bool, binding: bool) {
    let actual = guild_share_assertion_eligible(person, checked, binding);
    let personal = guild_share_assertion_eligible(true, true, false);
    let bound = guild_share_assertion_eligible(true, true, true);
    let unverified = guild_share_assertion_eligible(true, false, false);
    let machine = guild_share_assertion_eligible(false, true, false);
    assert((actual <==> person && checked && !binding) && personal && !bound && !unverified && !machine); // checks guild_share_assertion_rule with check_guild_share_assertion in retained_identity::guild_share_requires_verified_unbound_person
}

}
