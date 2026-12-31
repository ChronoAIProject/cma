//! A grant adds just its own bit, including when repeated. The set adapter
//! folds this step so a caller can supply an iterator of unbounded length.
use super::Capability::{self, *};
use crate::CoreError;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permissions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ALL: [Capability; 17] = [
    CreateSandbox,
    UseOwnSandboxes,
    DeleteOwnSandbox,
    ManageOwnProfiles,
    ManageOwnBots,
    PublishTriggers,
    LaunchTriggers,
    ReadAllSandboxes,
    ControlAnySandbox,
    ReadRuntimeInventory,
    ReadEventLog,
    ReadActivityLog,
    ReadUserDirectory,
    ConfigurePlatform,
    ManageGatewayRecords,
    ManageProviderBindings,
    UseBindingConversations,
];

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures added(mask, item, r)))]
pub fn grants(mask: u32, item: Capability) -> u32 {
    mask | grant_bit(item)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == bit_for(item)))]
pub fn grant_bit(item: Capability) -> u32 {
    match item {
        CreateSandbox => 1,
        UseOwnSandboxes => 2,
        DeleteOwnSandbox => 4,
        ManageOwnProfiles => 8,
        ManageOwnBots => 16,
        PublishTriggers => 32,
        LaunchTriggers => 64,
        ReadAllSandboxes => 128,
        ControlAnySandbox => 256,
        ReadRuntimeInventory => 512,
        ReadEventLog => 1024,
        ReadActivityLog => 2048,
        ReadUserDirectory => 4096,
        ConfigurePlatform => 8192,
        ManageGatewayRecords => 16384,
        ManageProviderBindings => 32768,
        UseBindingConversations => 65536,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == in_mask(mask, item)))]
pub fn granted(mask: u32, item: Capability) -> bool {
    mask & grant_bit(item) != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures r == permitted(caps, requested)))]
pub fn allows(caps: &[Capability], requested: Capability) -> bool {
    caps.contains(&requested)
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures required(caps, requested, r)))]
pub fn require(caps: &[Capability], requested: Capability) -> Result<(), CoreError> {
    if allows(caps, requested) {
        Ok(())
    } else {
        Err(CoreError::Forbidden)
    }
}

/// Rule — The folded mask contains exactly the items delivered by the supplied iterator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mask_for_iterator(input, result)))]
pub fn grant_mask<I: Iterator<Item = Capability>>(input: I) -> u32 {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = input; }
    let mask = input.fold(0, grants);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::std_specs::iter::{fold_prefix, IteratorSpec};

        proof fn update_bit(mask: u32, bit: u32, query: u32)
            requires bit > 0, (bit & sub(bit, 1u32)) == 0,
                     query > 0, (query & sub(query, 1u32)) == 0,
            ensures (((mask | bit) & query) != 0) == (bit == query || (mask & query) != 0),
        {
            assert((((mask | bit) & query) != 0) == (bit == query || (mask & query) != 0))
                by(bit_vector) requires
                    bit > 0, (bit & sub(bit, 1u32)) == 0,
                    query > 0, (query & sub(query, 1u32)) == 0;
        }

        proof fn one_bit(bit: u32)
            requires bit == 1 || bit == 2 || bit == 4 || bit == 8 || bit == 16 || bit == 32
                || bit == 64 || bit == 128 || bit == 256 || bit == 512 || bit == 1024
                || bit == 2048 || bit == 4096 || bit == 8192 || bit == 16384
                || bit == 32768 || bit == 65536,
            ensures bit > 0, (bit & sub(bit, 1u32)) == 0,
        {
            assert(bit > 0 && (bit & sub(bit, 1u32)) == 0) by(bit_vector) requires
                bit == 1 || bit == 2 || bit == 4 || bit == 8 || bit == 16 || bit == 32
                || bit == 64 || bit == 128 || bit == 256 || bit == 512 || bit == 1024
                || bit == 2048 || bit == 4096 || bit == 8192 || bit == 16384
                || bit == 32768 || bit == 65536;
        }

        proof fn trace_membership(items: Seq<Capability>, masks: Seq<u32>, query: Capability)
            requires masks.len() == items.len() + 1, masks[0] == 0,
                forall|i:int| 0 <= i < items.len() ==> added(masks[i], #[trigger] items[i], masks[i+1]),
            ensures in_mask(masks.last(), query) == items.contains(query),
            decreases items.len(),
        {
            let requested = bit_for(query);
            if items.len() == 0 {
                assert((0u32 & requested) == 0) by(bit_vector);
            } else {
                let i = items.len() - 1;
                let item = items[i];
                let bit = bit_for(item);
                one_bit(bit);
                one_bit(requested);
                trace_membership(items.drop_last(), masks.drop_last(), query);
                assert(masks[i] == masks.drop_last().last());
                assert(added(masks[i], item, masks.last()));
                update_bit(masks[i], bit, requested);
                assert((bit == requested) == (item == query));
                if items.contains(query) {
                    let j = choose|j:int| 0 <= j < items.len() && items[j] == query;
                    if j < i { assert(items.drop_last()[j] == query); }
                }
                if items.drop_last().contains(query) {
                    let j = choose|j:int| 0 <= j < i && items.drop_last()[j] == query;
                    assert(items[j] == query);
                }
                assert(items.contains(query) == (items.drop_last().contains(query) || item == query));
            }
        }

        if original.obeys_prophetic_iter_laws() {
            let items = original.remaining();
            let produces = original.produces();
            let masks = choose|masks: Seq<u32>| fold_prefix(items, produces, 0u32, grants, masks)
                && masks.len() == items.len() + 1 && mask == masks.last();
            assert forall|i:int| 0 <= i < items.len()
                implies added(masks[i], #[trigger] items[i], masks[i + 1]) by
            {
                assert(call_ensures(grants, (masks[i], items[i]), masks[i + 1]));
            }
            assert forall|q: Capability| #[trigger] in_mask(mask, q) == items.contains(q) by {
                trace_membership(items, masks, q);
            }
        }
    }
    mask
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GrantValues {
    items: [Capability; ALL.len()],
    used: usize,
}

/// Rule — The occupied prefix contains exactly the granted capabilities in declaration order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordered_grant_values(mask, &result)))]
pub fn values_for_mask(mask: u32) -> GrantValues {
    let mut items = ALL;
    let mut used = 0;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            used <= index <= ALL.len(),
            items@.take(used as int) == ALL@.take(index as int).filter(select_grant(mask)),
        decreases ALL.len() - index,
    ))]
    while index < ALL.len() {
        let item = ALL[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost prior = ALL@.take(index as int);
            let ghost occupied = items@.take(used as int);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(ALL@.take(index as int + 1) =~= prior.push(item));
            prior.lemma_filter_push(item, select_grant(mask));
        }
        let included = granted(mask, item);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(select_grant(mask)(item) == included); }
        if included {
            items[used] = item;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(items@.take(used as int + 1) =~= occupied.push(item));
            }
            used += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(items@.take(used as int) == prior.push(item).filter(select_grant(mask)));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(ALL@.take(index as int) =~= ALL@); }
    GrantValues { items, used }
}

impl GrantValues {
    /// Rule — Borrow only the selected capability prefix.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires fits_grant_buffer(self),
        ensures grant_slice_rule(self, result),
    ))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn as_slice(&self) -> &[Capability] {
        let items: &[Capability] = &self.items;
        &items[..self.used]
    }

    /// Rule — Preserve the exact ordered grant prefix for an owned iterator.
    #[cfg_attr(verus_keep_ghost, verus_spec(parts =>
        requires fits_grant_buffer(&self),
        ensures grant_owned_prefix_rule(&self, parts),
    ))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn into_prefix_parts(self) -> ([Capability; ALL.len()], usize) {
        (self.items, self.used)
    }
}

/// Rule — Retain all and only the input grants, once each, in capability declaration order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capability_projection(input, &result)))]
pub fn grant_values<I: Iterator<Item = Capability>>(input: I) -> GrantValues {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost original = input; }
    let mask = grant_mask(input);
    let values = values_for_mask(mask);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        use vstd::std_specs::iter::IteratorSpec;
        if original.obeys_prophetic_iter_laws() {
            let entries = original.remaining();
            assert forall|item: Capability|
                #[trigger] select_grant(mask)(item) == seen_capability(entries)(item) by {
                assert(in_mask(mask, item) == entries.contains(item));
            }
            assert(select_grant(mask) =~= seen_capability(entries));
        }
    }
    values
}
