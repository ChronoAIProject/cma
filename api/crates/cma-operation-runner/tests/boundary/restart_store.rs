use cma_operation_runner::fenced_timeout::restart_store_rules::{
    restart_pin_entry, restart_pin_provenance, restart_pin_runtime, RestartPinProvenance,
    RestartPinRuntime,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[test]
fn only_the_original_executing_request_admits_a_pin() {
    let provenance = 7;
    let original = Some(&provenance);
    let pin = |kind, phase, fence, owner_slot, request_slot, attachment, original| {
        restart_pin_entry(kind, phase, 3, fence, owner_slot, request_slot, attachment, original)
    };
    let restart = MajorOpKind::RestartAgent;
    let executing = OpExecPhase::Executing;
    assert_eq!(pin(restart, executing, 3, "agent", "agent", "agent", original), original);
    assert_eq!(pin(restart, executing, 3, "agent", "agent", "agent", None), None);
    assert_eq!(pin(restart, executing, 4, "agent", "agent", "agent", original), None);
    assert_eq!(pin(restart, executing, 3, "changed", "agent", "agent", original), None);
    assert_eq!(pin(restart, executing, 3, "agent", "agent", "changed", original), None);
    assert_eq!(pin(MajorOpKind::StopAgent, executing, 3, "agent", "agent", "agent", original), None);
    assert_eq!(pin(restart, OpExecPhase::FencingRollback, 3, "agent", "agent", "agent", original), None);
}

#[test]
fn runtime_and_provenance_compare_every_original_coordinate() {
    let runtime = RestartPinRuntime {
        sandbox: "sandbox",
        generation: 7,
        home: "home",
        boot: "boot",
    };
    let left = RestartPinProvenance {
        originating_fence: 6,
        runtime,
        workspace: Some("workspace"),
    };
    assert!(restart_pin_provenance(left, left));
    for changed in [
        RestartPinRuntime { sandbox: "changed", ..runtime },
        RestartPinRuntime { generation: 8, ..runtime },
        RestartPinRuntime { home: "changed", ..runtime },
        RestartPinRuntime { boot: "changed", ..runtime },
    ] {
        assert!(!restart_pin_runtime(runtime, changed));
        assert!(!restart_pin_provenance(left, RestartPinProvenance { runtime: changed, ..left }));
    }
    assert!(!restart_pin_provenance(left, RestartPinProvenance { originating_fence: 7, ..left }));
    assert!(!restart_pin_provenance(left, RestartPinProvenance { workspace: Some(""), ..left }));
    let absent = RestartPinProvenance { workspace: None, ..left };
    assert!(!restart_pin_provenance(left, absent));
    assert!(!restart_pin_provenance(absent, left));
    assert!(restart_pin_provenance(absent, absent));
}
