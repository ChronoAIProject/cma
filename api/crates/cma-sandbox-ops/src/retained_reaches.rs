#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_reaches_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedGrant<'a, T> {
    pub floor: u64,
    pub services: &'a [T],
}

/// Borrow the original grant and every expansion already in force at the retained credential generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_reach_groups_rule(original, grants, generation, result)))]
pub fn retained_reach_groups<'a, T>(
    original: &'a [T],
    grants: &[RetainedGrant<'a, T>],
    generation: u64,
) -> Vec<&'a [T]> {
    let mut selected = Vec::new();
    selected.push(original);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= grants.len(),
            selected@ == seq![original] + prior_reach_grants(grants@.take(index as int), generation),
        decreases grants.len() - index,
    ))]
    while index < grants.len() {
        let grant = &grants[index];
        if crate::rules::retained_grant(grant.floor, generation) {
            selected.push(grant.services);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = grants@.take(index as int + 1);
            assert(prefix.drop_last() =~= grants@.take(index as int));
            assert(prefix.last() == grants@[index as int]);
            reveal_with_fuel(prior_reach_grants, 2);
            assert(selected@ =~= seq![original] + prior_reach_grants(prefix, generation));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(grants@.take(index as int) =~= grants@);
    }
    selected
}
