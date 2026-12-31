verus! {
impl vstd::std_specs::cmp::PartialEqSpecImpl for Capability {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { self == other }
}

// Bit positions are the declared capability order. Start at zero. Each
// step sets exactly the named bit and preserves every unrelated bit.
pub open spec fn bit_for(item: Capability) -> u32 {
    seq![
        1u32, 2u32, 4u32, 8u32, 16u32, 32u32, 64u32, 128u32, 256u32,
        512u32, 1024u32, 2048u32, 4096u32, 8192u32, 16384u32, 32768u32, 65536u32,
    ][item as u32 as int]
}

pub open spec fn added(mask: u32, item: Capability, result: u32) -> bool {
    result == (mask | bit_for(item))
}

pub open spec fn in_mask(mask: u32, item: Capability) -> bool {
    (mask & bit_for(item)) != 0
}

// No combination of other permissions grants the requested action.
pub open spec fn permitted(caps: &[Capability], requested: Capability) -> bool {
    exists |i: int| 0 <= i < caps@.len() && #[trigger] caps@[i] == requested
}

pub open spec fn required(caps: &[Capability], requested: Capability,
                         result: Result<(), CoreError>) -> bool {
    if permitted(caps, requested) { result == Ok(()) }
    else { result == Err(CoreError::Forbidden) }
}
#[verifier::prophetic]
pub open spec fn mask_for_iterator<I: Iterator<Item = Capability>>(input: I, mask: u32) -> bool {
    use vstd::std_specs::iter::IteratorSpec;
    input.obeys_prophetic_iter_laws() ==> forall|cap: Capability|
        #[trigger] in_mask(mask, cap) == input.remaining().contains(cap)
}

pub open spec fn select_grant(mask: u32) -> spec_fn(Capability) -> bool {
    |cap| in_mask(mask, cap)
}

pub closed spec fn occupied_grants(values: &GrantValues) -> Seq<Capability> {
    values.items@.take(values.used as int)
}

pub closed spec fn fits_grant_buffer(values: &GrantValues) -> bool {
    values.used <= ALL.len()
}

pub open spec fn ordered_grant_values(mask: u32, result: &GrantValues) -> bool {
    fits_grant_buffer(result) && occupied_grants(result) == ALL@.filter(select_grant(mask))
}

pub open spec fn seen_capability(entries: Seq<Capability>) -> spec_fn(Capability) -> bool {
    |item| entries.contains(item)
}

#[verifier::prophetic]
pub open spec fn capability_projection<I: Iterator<Item = Capability>>(
    input: I, values: &GrantValues,
) -> bool {
    use vstd::std_specs::iter::IteratorSpec;
    &&& fits_grant_buffer(values)
    &&& input.obeys_prophetic_iter_laws() ==>
        occupied_grants(values) == ALL@.filter(seen_capability(input.remaining()))
}

pub open spec fn grant_slice_rule(values: &GrantValues, result: &[Capability]) -> bool {
    result@ == occupied_grants(values)
}

pub open spec fn grant_owned_prefix_rule(
    values: &GrantValues, parts: ([Capability; ALL.len()], usize),
) -> bool {
    &&& parts.1 == occupied_grants(values).len()
    &&& parts.1 <= ALL.len()
    &&& parts.0@.take(parts.1 as int) == occupied_grants(values)
}
}
