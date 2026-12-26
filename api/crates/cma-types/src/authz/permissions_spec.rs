verus! {
impl vstd::std_specs::cmp::PartialEqSpecImpl for Capability {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { self == other }
}

// Bit positions are the declared capability order. Start at zero. Each
// step sets exactly the named bit and preserves every unrelated bit.
pub open spec fn bit_for(item: Capability) -> u32 {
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
