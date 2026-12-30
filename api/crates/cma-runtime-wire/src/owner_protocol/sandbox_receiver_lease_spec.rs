verus! {

pub open spec fn sandbox_receiver_lease_ms(lease: SandboxReceiverLease, result: u64) -> bool {
    match lease {
        SandboxReceiverLease::Standard => result == 1_000,
        SandboxReceiverLease::Startup => result == 3_000,
    }
}

pub open spec fn sandbox_receiver_offer_rule(
    opted_in: bool, advertised_ms: u64, result: Option<SandboxReceiverLease>,
) -> bool {
    if advertised_ms == 1_000 {
        result == Some(SandboxReceiverLease::Standard)
    } else if opted_in && advertised_ms == 3_000 {
        result == Some(SandboxReceiverLease::Startup)
    } else {
        result.is_none()
    }
}

}
