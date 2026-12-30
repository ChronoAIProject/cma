use cma_runtime_wire::owner_protocol::{
    sandbox_receiver_offer, SandboxReceiverLease, SANDBOX_STARTUP_RECEIVER_HEADER,
    SANDBOX_STARTUP_RECEIVER_OPT_IN,
};

#[test]
fn mixed_versions_keep_the_standard_offer_and_opt_in_is_required() {
    use SandboxReceiverLease::{Standard, Startup};

    assert_eq!(SANDBOX_STARTUP_RECEIVER_HEADER, "x-cma-sandbox-startup-receiver");
    assert_eq!(SANDBOX_STARTUP_RECEIVER_OPT_IN, "1");
    assert_eq!(sandbox_receiver_offer(true, 1_000), Some(Standard));
    assert_eq!(sandbox_receiver_offer(false, 1_000), Some(Standard));
    assert_eq!(sandbox_receiver_offer(false, 3_000), None);
    assert_eq!(sandbox_receiver_offer(true, 3_000), Some(Startup));
    assert_eq!(Standard.millis(), 1_000);
    assert_eq!(Startup.millis(), 3_000);
    for invalid in [0, 999, 1_001, 2_999, 3_001, u64::MAX] {
        assert_eq!(sandbox_receiver_offer(false, invalid), None);
        assert_eq!(sandbox_receiver_offer(true, invalid), None);
    }
}
