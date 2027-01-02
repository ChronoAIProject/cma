use cma_core_store::retained_provider_readback::revive_dispatch_rules::{
    lower_hex_32, revive_dispatch_authorized, revive_dispatch_readback, ReviveDispatchFacts,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};

#[test]
fn a_boot_has_exactly_32_lowercase_digits() {
    assert!(lower_hex_32("0123456789abcdef".repeat(2).as_bytes()));
    for refused in [
        "f".repeat(31),
        "f".repeat(33),
        "F".repeat(32),
        "g".repeat(32),
        format!("{} ", "f".repeat(31)),
        String::new(),
    ] {
        assert!(!lower_hex_32(refused.as_bytes()), "{refused}");
    }
}

#[test]
fn a_batch_goes_only_to_a_new_boot_of_the_retained_runtime() {
    let facts = ReviveDispatchFacts {
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
        status: SandboxStatus::Reviving,
        sandbox: "sandbox",
        requested_sandbox: "sandbox",
        owner_epoch: 3,
        generation: 7,
        newest_generation: 7,
        payload: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        runtime: "runtime",
        retained_runtime: Some("runtime"),
        boot: "0123456789abcdef0123456789abcdef",
        stopped_boot: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        home: "home",
        retained_home: Some("home"),
    };
    assert!(revive_dispatch_authorized(&facts));
    assert!(revive_dispatch_readback(&facts, Some("recorded"), "recorded"));
    assert!(!revive_dispatch_readback(&facts, Some("released"), "recorded"));
    assert!(!revive_dispatch_readback(&facts, None, "recorded"));
    let foreign = ReviveDispatchFacts { requested_sandbox: "other", ..facts };
    assert!(!revive_dispatch_readback(&foreign, Some("recorded"), "recorded"));
    assert!(revive_dispatch_authorized(&ReviveDispatchFacts {
        stopped_boot: None,
        ..facts
    }));
    let refused = |change: fn(&mut ReviveDispatchFacts<'static>)| {
        let mut changed = facts;
        change(&mut changed);
        !revive_dispatch_authorized(&changed)
    };
    assert!(refused(|facts| facts.kind = MajorOpKind::PauseSandbox));
    assert!(refused(|facts| facts.phase = OpExecPhase::FencingRollback));
    assert!(refused(|facts| facts.status = SandboxStatus::Paused));
    assert!(refused(|facts| facts.requested_sandbox = "other"));
    assert!(refused(|facts| facts.owner_epoch = 0));
    assert!(refused(|facts| facts.newest_generation = 8));
    assert!(refused(|facts| {
        facts.generation = 0;
        facts.newest_generation = 0;
    }));
    assert!(refused(|facts| facts.boot = "ABCDEF0123456789ABCDEF0123456789"));
    assert!(refused(|facts| facts.payload = "a"));
    assert!(refused(|facts| facts.payload = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"));
    assert!(refused(|facts| facts.runtime = "other"));
    assert!(refused(|facts| facts.retained_runtime = None));
    assert!(refused(|facts| facts.boot = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    assert!(refused(|facts| facts.home = "other"));
    assert!(refused(|facts| facts.retained_home = None));
}
