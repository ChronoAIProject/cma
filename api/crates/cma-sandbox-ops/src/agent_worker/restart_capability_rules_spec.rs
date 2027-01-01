verus! {

pub open spec fn capability_advertised(offered: RestartCapabilityFlags, capability: Capability) -> bool {
    match capability {
        Capability::Conversation => offered.0,
        Capability::Snapshot => offered.1,
        Capability::Steer => offered.2,
        Capability::Interrupt => offered.3,
        Capability::Usage => offered.4,
        Capability::Resources => offered.5,
    }
}

pub open spec fn restart_capabilities_cover_rule(
    offered: RestartCapabilityFlags, required: Seq<Capability>, result: bool,
) -> bool {
    result <==> forall|i: int| 0 <= i < required.len() ==> capability_advertised(offered, #[trigger] required[i])
}

}
