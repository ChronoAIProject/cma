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
}
